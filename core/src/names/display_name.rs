//! Channel and category names as shown: computed when shown, never stored. 1.5's DisplayName.kt, character for character.
//! Also the few places where Java reads characters differently from Rust.
use regex::Regex;
use std::borrow::Cow;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

/// Kotlin's `isWhitespace`: no U+0085, but the four separator controls.
pub(crate) fn is_ws(c: char) -> bool { (c.is_whitespace() && c != '\u{85}') || ('\u{1c}'..='\u{1f}').contains(&c) }
pub(crate) fn trim(s: &str) -> &str { s.trim_matches(is_ws) }

/// Java's `Character.isLetter`: the letter categories only (Rust's `is_alphabetic` takes marks too).
pub(crate) fn is_letter(c: char) -> bool {
    static LETTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\p{L}").unwrap());
    if c.is_ascii() { c.is_ascii_alphabetic() } else { LETTER.is_match(c.encode_utf8(&mut [0; 4])) }
}

/// Java compares ignoring case one UTF-16 unit at a time, so characters beyond the first plane only match themselves.
fn same_ignoring_case(a: char, b: char) -> bool {
    fn upper(c: char) -> char { let mut u = c.to_uppercase(); match (u.next(), u.next()) { (Some(u), None) => u, _ => c } }
    a == b || (a <= '\u{ffff}' && b <= '\u{ffff}' && (upper(a) == upper(b) || upper(a).to_lowercase().next() == upper(b).to_lowercase().next()))
}

/// The bytes of `hay` from its start that match `needle` ignoring case.
fn prefix_len(hay: &str, needle: &str) -> Option<usize> {
    let mut h = hay.chars();
    let mut n = 0;
    for c in needle.chars() {
        let d = h.next().filter(|&d| same_ignoring_case(c, d))?;
        n += d.len_utf8();
    }
    Some(n)
}

/// Where `needle` (not empty) is next in `hay`, ignoring case.
pub(crate) fn find_ignoring_case(hay: &str, needle: &str) -> Option<(usize, usize)> {
    hay.char_indices().find_map(|(i, _)| prefix_len(&hay[i..], needle).map(|n| (i, i + n)))
}

const SEP: &[char] = &[' ', '\t', '|', ':', '-', '_'];

/// Comma-separated user list. "X" removes X at either end; "X=Y" replaces X there with Y. Entries made only of separators are dropped.
pub fn parse_strip_list(s: &str) -> Vec<String> {
    s.split(',').map(trim).filter(|e| e.split('=').next().unwrap_or("").chars().any(|c| !SEP.contains(&c))).map(str::to_string).collect()
}

/// Small letters ("ᴿᴬᵂ") as plain ones, one char for one char, so matches on it cut the original at the same place.
fn fold(s: &str) -> Cow<'_, str> {
    if s.chars().all(|c| c < '\u{a0}') { return s.into(); }
    s.chars().map(|c| {
        if c > '\u{ffff}' { return c; }
        let mut n = std::iter::once(c).nfkc();
        match (n.next(), n.next()) { (Some(x), None) if x <= '\u{ffff}' => x, _ => c }
    }).collect::<String>().into()
}

/// Remove special characters: rides in the channel clean-up list as this marker.
pub const STRIP_SYMBOLS: &str = "\u{1}symbols";
/// Capitalise names: rides in the clean-up list as this marker too.
pub const STRIP_CAPS: &str = "\u{1}caps";

/// A playlist's channel clean-up list, plus the markers that are on.
pub fn channel_strip(name_strip: Option<&str>, symbols: bool, caps: bool) -> Vec<String> {
    let mut v = parse_strip_list(name_strip.unwrap_or(""));
    if symbols { v.push(STRIP_SYMBOLS.into()); }
    if caps { v.push(STRIP_CAPS.into()); }
    v
}

// Words left in capitals: channel and network initials that read as words, and sizes.
const KEEP_CAPS: &[&str] = &["ITV", "STV", "UTV", "HBO", "ESPN", "AMC", "ABC", "MTV", "RTE", "RTÉ", "UHD", "FHD", "USA", "VIP", "NFL", "NBA", "NHL",
    "MLB", "UFC", "WWE", "EPL", "PPV", "DAZN", "TVE", "RAI", "ORF", "ARD", "ZDF", "RTL", "SBS", "AXN", "CNBC", "HGTV", "TLC", "QVC", "CBC", "CTV",
    "PBS", "EWTN", "BEIN", "TUDN", "NOS", "RAW", "UEFA", "FIFA", "AFC", "NCAA", "ATP", "WTA", "TNT", "TV", "HD", "SD", "UK", "US", "EU"];
const SMALL: &[&str] = &["OF", "IN", "ON", "AT", "TO", "BY", "MY", "GO", "IS", "IT", "AN", "OR"];

/// "SKY MOVIES ACTION" → "Sky Movies Action". Only a name with no small letters, sizes (1080p, x265) aside; initials stay.
pub fn capitalise(name: &str) -> String {
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{L}+").unwrap());
    static SIZE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{L}*\d[\p{L}\d]*").unwrap());
    // Java looks at UTF-16 halves, so a small letter beyond the first plane does not count.
    if SIZE.replace_all(name, "").chars().any(|c| c <= '\u{ffff}' && c.is_lowercase()) { return name.into(); }
    WORD.replace_all(name, |m: &regex::Captures| {
        let w = &m[0];
        let initials = w.encode_utf16().count() <= 2 && !SMALL.contains(&w) || KEEP_CAPS.contains(&w) || !w.contains(|c| "AEIOUYÁÉÍÓÚÀÈÌÒÙÄËÏÖÜ".contains(c));
        let first = w.chars().next().map_or(0, char::len_utf8);
        if initials { w.to_string() } else { format!("{}{}", &w[..first], w[first..].to_lowercase()) }
    }).into_owned()
}

/// Superscript and small letters, circled and boxed letters, symbols and emoji; a "/" between two runs goes too.
pub fn remove_symbols(name: &str) -> String {
    static SYMBOLS: LazyLock<Regex> = LazyLock::new(|| {
        let sym = r"[\u{B2}\u{B3}\u{B9}\u{2B0}-\u{2FF}\u{1D00}-\u{1DBF}\u{2070}-\u{209F}\u{2460}-\u{24FF}\u{1F100}-\u{1F1FF}\p{So}]";
        Regex::new(&format!("{sym}+(?:/{sym}+)*")).unwrap()
    });
    static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(" {2,}").unwrap());
    let mut s = if name.chars().all(|c| c < '\u{a0}') { Cow::Borrowed(name) } else { SYMBOLS.replace_all(name, " ") };
    if s.contains("  ") { s = SPACES.replace_all(&s, " ").into_owned().into(); }
    s.trim_matches(SEP).to_string()
}

/// Whole words only: "UK" mustn't eat the start of "UKTV". (Java sees half of a character beyond the first plane: never a letter.)
fn boundary(entry_edge: Option<char>, neighbour: Option<char>) -> bool {
    static WORDY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}\p{Nd}]").unwrap());
    let wordy = |c: Option<char>| c.is_some_and(|c| c <= '\u{ffff}' && WORDY.is_match(c.encode_utf8(&mut [0; 4])));
    !wordy(entry_edge) || !wordy(neighbour)
}

fn starts_with_word(f: &str, e: &str) -> bool {
    prefix_len(f, e).is_some_and(|n| n < f.len() && boundary(e.chars().last(), f[n..].chars().next()))
}
fn ends_with_word(f: &str, e: &str) -> bool {
    let mut rest = f.chars().rev();
    e.chars().rev().all(|c| rest.next().is_some_and(|d| same_ignoring_case(c, d))) && rest.next().is_some_and(|d| boundary(e.chars().next(), Some(d)))
}
/// `s` without as many characters at its start as `like` has.
fn drop_first<'a>(s: &'a str, like: &str) -> &'a str { &s[s.char_indices().nth(like.chars().count()).map_or(s.len(), |x| x.0)..] }
fn drop_last<'a>(s: &'a str, like: &str) -> &'a str { &s[..s.char_indices().rev().nth(like.chars().count() - 1).map_or(0, |x| x.0)] }

pub fn display_name(name: &str, custom_name: Option<&str>, strip: &[String]) -> String {
    if let Some(c) = custom_name && !trim(c).is_empty() { return c.into(); }
    let has = |m: &str| strip.iter().any(|e| e == m);
    let (renames, removes): (Vec<&String>, Vec<&String>) = strip.iter().filter(|e| *e != STRIP_SYMBOLS && *e != STRIP_CAPS).partition(|e| e.contains('='));
    let mut s = if has(STRIP_SYMBOLS) { trim(&remove_symbols(name)).to_string() } else { trim(name).to_string() };
    let mut f = fold(&s).into_owned();
    let mut changed = true;
    while changed { // repeat so "4K: … HD" loses both ends
        changed = false;
        for e in &removes {
            if starts_with_word(&f, e) { s = drop_first(&s, e).trim_start_matches(SEP).into(); f = fold(&s).into_owned(); changed = true; }
            if ends_with_word(&f, e) { s = drop_last(&s, e).trim_end_matches(SEP).into(); f = fold(&s).into_owned(); changed = true; }
        }
    }
    for r in renames { // once each: "HD=HD" mustn't loop
        let (find, to) = r.split_once('=').unwrap_or((r, ""));
        let (find, to) = (trim(find), trim(to));
        if find.is_empty() { continue; }
        if starts_with_word(&f, find) {
            s = format!("{to}{}", drop_first(&s, find));
            if to.is_empty() { s = s.trim_start_matches(SEP).into(); }
            f = fold(&s).into_owned();
        }
        if ends_with_word(&f, find) {
            s = format!("{}{to}", drop_last(&s, find));
            if to.is_empty() { s = s.trim_end_matches(SEP).into(); }
            f = fold(&s).into_owned();
        }
    }
    if trim(&s).is_empty() { s = name.into(); }
    if has(STRIP_CAPS) { capitalise(&s) } else { s }
}

/// A channel's name as shown: a merged one without its quality tags.
pub fn channel_name(name: &str, custom_name: Option<&str>, merge_head: bool, strip: &[String]) -> String {
    if merge_head { display_name(&super::merge_key::base_name(name), custom_name, strip) } else { display_name(name, custom_name, strip) }
}

/// Provider divider rows such as "#### SKY CINEMA ####": any name starting with #.
pub fn is_header_channel(name: &str) -> bool { name.trim_start_matches(is_ws).starts_with('#') }

/// A category's name as shown: the user's own, else the provider's through the channel clean-up rules; never empty.
pub fn category_name(name: &str, custom_name: Option<&str>, strip: &[String]) -> String {
    let s = display_name(name, custom_name, strip);
    if s.is_empty() { "Uncategorised".into() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn show(name: &str, custom: Option<&str>, strip: &str) -> String { display_name(name, custom, &parse_strip_list(strip)) }

    #[test] fn parses_comma_list() { assert_eq!(parse_strip_list("UK|, US |, 4K: ,"), ["UK|", "US |", "4K:"]) }
    #[test] fn separator_only_entries_ignored() { assert_eq!(parse_strip_list("|, - ,HD"), ["HD"]) }
    #[test] fn strips_prefix_and_suffix_case_insensitive() {
        let s = "UK|, US |, 4K:, HD";
        assert_eq!(show("UK| BBC One", None, s), "BBC One");
        assert_eq!(show("us | CNN", None, s), "CNN");
        assert_eq!(show("4K: Sky Cinema HD", None, s), "Sky Cinema");
        assert_eq!(show("UK|ITV", None, s), "ITV");
    }
    #[test] fn leftover_separators_trimmed() { assert_eq!(show("UK - BBC Two", None, "UK"), "BBC Two") }
    #[test] fn only_at_edges() { assert_eq!(show("Sky UK| News", None, "UK|"), "Sky UK| News") }
    #[test] fn whole_words_only() {
        assert_eq!(show("UKTV Gold", None, "UK"), "UKTV Gold");
        assert_eq!(show("CBBC", None, "BBC"), "CBBC");
    }
    #[test] fn custom_name_wins() { assert_eq!(show("UK| BBC One", Some("Mine"), "UK|"), "Mine") }
    #[test] fn strip_never_empties_name() { assert_eq!(show("BBC", None, "BBC"), "BBC") }
    #[test] fn strip_matches_small_letters() { assert_eq!(show("UK: SKY ONE ᴿᴬᵂ", None, "RAW"), "UK: SKY ONE") }
    #[test] fn rename_replaces_prefix_or_suffix() {
        let r = "3840P=4K, UK:=GB:";
        assert_eq!(show("UK: SKY CINEMA ³⁸⁴⁰ᴾ", None, r), "GB: SKY CINEMA 4K");
        assert_eq!(show("ITV ᴴᴰ", None, r), "ITV ᴴᴰ");
        assert_eq!(show("SKY 3840PLUS", None, r), "SKY 3840PLUS");
    }
    #[test] fn rename_to_nothing_strips() { assert_eq!(show("SKY ᴿᴬᵂ", None, "RAW="), "SKY") }
    #[test] fn remove_special_characters() {
        let on = channel_strip(Some("UK:"), true, false);
        let d = |n: &str| display_name(n, None, &on);
        assert_eq!(d("UK: BBC ONE ᴴᴰ/ᴿᴬᵂ"), "BBC ONE");
        assert_eq!(d("CHANNEL 4 LONDON ◉"), "CHANNEL 4 LONDON");
        assert_eq!(d("ⓋⒾⓅ SKY SPORTS ⁴ᴷ"), "SKY SPORTS");
        assert_eq!(d("ZDF Österreich"), "ZDF Österreich");
        assert_eq!(display_name("CHANNEL 4 LONDON ◉", None, &channel_strip(Some(""), false, false)), "CHANNEL 4 LONDON ◉");
    }
    #[test] fn capitalises_all_caps_names_only() {
        for (from, to) in [("SKY MOVIES ACTION", "Sky Movies Action"), ("BBC ONE HD", "BBC One HD"), ("ITV 4K", "ITV 4K"), ("HISTORY OF FILM", "History Of Film"),
            ("SKY SPORTS F1", "Sky Sports F1"), ("Sky Movies Action", "Sky Movies Action"), ("SKY NEWS (720p)", "Sky News (720p)"),
            ("SKY ONE 1080p 50fps x265", "Sky One 1080p 50fps x265"), ("KQED San Francisco (720p)", "KQED San Francisco (720p)")] {
            assert_eq!(capitalise(from), to);
        }
        assert_eq!(display_name("UK: SKY NEWS", None, &channel_strip(Some(""), false, true)), "UK: Sky News");
        assert_eq!(display_name("SKY NEWS", None, &channel_strip(Some(""), false, false)), "SKY NEWS");
    }
    #[test] fn category_name_strips_and_renames() {
        assert_eq!(category_name("UK| GENERAL ʰᵉᵛᶜ", None, &parse_strip_list("UK|, hevc=HEVC")), "GENERAL HEVC");
    }
    #[test] fn category_name_never_empty() {
        assert_eq!(category_name("UK|", None, &parse_strip_list("UK|")), "UK|");
        assert_eq!(category_name("", None, &[]), "Uncategorised");
    }
    #[test] fn header_rows() { assert!(is_header_channel("  ## SKY ##")); assert!(!is_header_channel("SKY #1")) }
}
