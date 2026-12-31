//! What duplicate channels share, their quality, and which copy to play: the pure parts of 1.5's ChannelMerge.kt.
use super::countries::PopularRow;
use super::display_name::{display_name, trim};
use regex::Regex;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

/// Superscript tags (BBC One ᴿᴬᵂ, ⁴ᴷ) get a space before them and become plain letters.
fn plain(name: &str) -> Cow<'_, str> {
    static SUPER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\u{B2}\u{B3}\u{B9}\u{1D2C}-\u{1D6A}\u{1D9B}-\u{1DBF}\u{2070}-\u{209F}\u{2C7D}]+").unwrap());
    if name.chars().all(|c| c < '\u{a0}') { return name.into(); }
    SUPER.replace_all(name, " $0").nfkc().collect::<String>().into()
}

/// A pattern whose group 1 must not touch a letter or number on either side (the regex crate has no look-around).
fn whole_word(tags: &str) -> Regex { Regex::new(&format!(r"(?i)(?:^|(?-i:[^\p{{L}}\p{{N}}]))({tags})(?:$|(?-i:[^\p{{L}}\p{{N}}]))")).unwrap() }
/// Quality tags, longest first; whole words only.
static TAG: LazyLock<Regex> = LazyLock::new(|| whole_word(r"2160p|4k|uhd|1080[pi]?|fhd|720p?|hd|576[pi]?|480p?|sd|hevc|[hx]\.?26[45]|hdr|raw|[56]0\s?fps"));

fn tags(s: &str) -> impl Iterator<Item = regex::Match<'_>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let tag = TAG.captures_at(s, at)?.get(1)?;
        at = tag.end();
        Some(tag)
    })
}
fn replace_tags(s: &str, with: &str) -> String {
    let (mut out, mut end) = (String::with_capacity(s.len()), 0);
    for t in tags(s) {
        out.push_str(&s[end..t.start()]);
        out.push_str(with);
        end = t.end();
    }
    out + &s[end..]
}

static NOT_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}]+").unwrap());

/// The name after the playlist's channel clean-up `strip`, without quality tags, number words as digits, letters and digits only,
/// lower case. Empty = never merged.
pub fn merge_key(name: &str, strip: &[String]) -> String {
    // Channel One = Channel 1. shortcut: English number words only.
    const WORDS: [&str; 21] = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
        "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen", "twenty"];
    let s = replace_tags(&plain(&display_name(name, None, strip)), " ").to_lowercase();
    let mut out = String::with_capacity(s.len());
    for w in NOT_WORD.split(&s).filter(|w| !w.is_empty()) {
        if !out.is_empty() { out.push(' '); }
        match WORDS.iter().position(|n| *n == w) { Some(i) => out.push_str(&i.to_string()), None => out.push_str(w) }
    }
    out
}

/// The shown name of a merged channel: `name` without its quality tags (or `name` itself if nothing would be left).
pub fn base_name(name: &str) -> String {
    static EMPTY_BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(\s*\)|\[\s*\]").unwrap());
    static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
    let s = replace_tags(&plain(name), "");
    let s = EMPTY_BRACKETS.replace_all(&s, "");
    let s = SPACES.replace_all(&s, " ");
    let s = trim(&s).trim_matches(['-', '|', ':', '_', '/', ' ']);
    if trim(s).is_empty() { name.into() } else { s.into() }
}

/// 4 = 4K / HDR, 3 = 1080 / HEVC / RAW, 2 = HD / 720, 1 = no tag, 0 = SD; the best tag in the name counts.
pub fn quality_rank(name: &str) -> u8 {
    tags(&plain(name)).map(|t| match t.as_str().to_lowercase().replace('.', "").as_str() {
        "2160p" | "4k" | "uhd" | "hdr" => 4,
        "1080" | "1080p" | "1080i" | "fhd" | "hevc" | "h265" | "x265" | "raw" => 3,
        "720" | "720p" | "hd" => 2,
        "576" | "576p" | "576i" | "480" | "480p" | "sd" => 0,
        _ => 1,
    }).max().unwrap_or(1)
}

/// The UHD versions of the channel `id` called `name` among `rows` (the same name but for its tags, not another country's); none when it is UHD itself.
pub fn uhd_of(id: i64, name: &str, rows: &[PopularRow], strip: &[String]) -> Vec<i64> {
    let key = merge_key(name, strip);
    if key.is_empty() || quality_rank(name) == 4 { return Vec::new(); }
    let country = rows.iter().find(|r| r.id == id).and_then(|r| r.country.as_deref());
    rows.iter().filter(|r| r.id != id && quality_rank(&r.name) == 4 && (country.is_none() || r.country.is_none() || r.country.as_deref() == country) && merge_key(&r.name, strip) == key)
        .map(|r| r.id).collect()
}

/// A merged source's measured video height, bitrate (bits/s) and frames a second; 0 = not known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Quality { pub height: i64, pub bitrate: i64, pub fps: i64 }

/// One copy of a merged channel.
#[derive(Clone, Copy, Debug)]
pub struct Source<'a> { pub id: i64, pub name: &'a str }

/// The name's tag as a height (FHD 1080, HD 720…), 0 when it has none.
pub fn tag_height(name: &str) -> i64 { match quality_rank(name) { 4 => 2160, 3 => 1080, 2 => 720, 0 => 480, _ => 0 } }

/// "50fps" / "60fps" (or ⁵⁰ᶠᵖˢ) in the name, 0 when it says none.
pub fn tag_fps(name: &str) -> i64 {
    static FPS: LazyLock<Regex> = LazyLock::new(|| whole_word(r"[56]0\s?fps"));
    FPS.captures(&plain(name)).map_or(0, |c| if c[1].starts_with('5') { 50 } else { 60 })
}

/// Highest measured height (the name's tag where unmeasured), then frame rate, then bitrate; the earlier source (the head first) on a tie.
/// An unmeasured source whose name doesn't say it is worse is played first, once, so its real height is learned; not once 1080p or better
/// is known. None only when `all` is empty.
pub fn best_by_quality<'a, 'n>(all: &'a [Source<'n>], q: &HashMap<i64, Quality>) -> Option<&'a Source<'n>> {
    let height = |c: &Source| q.get(&c.id).map_or_else(|| tag_height(c.name), |m| m.height);
    let fps = |c: &Source| q.get(&c.id).map(|m| m.fps).filter(|&f| f > 0).unwrap_or_else(|| tag_fps(c.name));
    // max_by_key takes the last of equals: reversed, that is the earliest.
    let best = all.iter().rev().max_by_key(|c| (height(c), fps(c), q.get(&c.id).map_or(0, |m| m.bitrate)))?;
    let h = height(best);
    if !q.contains_key(&best.id) || h >= 1080 { return Some(best); }
    Some(all.iter().find(|c| !q.contains_key(&c.id) && { let t = tag_height(c.name); t == 0 || t >= h }).unwrap_or(best))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::names::countries::PopularRow;
    fn key(n: &str) -> String { merge_key(n, &[]) }

    // ChannelMergeTest.keysAndRanks
    #[test] fn keys_and_ranks() {
        for n in ["BBC One HD", "BBC One HEVC", "BBC One 4K"] { assert_eq!(key(n), "bbc 1") }
        assert_eq!(key("UK: Sky Atlantic ᴴᴰ"), "uk sky atlantic");
        assert_ne!(key("BBC Two HD"), key("BBC One HD"));
        assert_eq!(key("HD"), "");
        assert_eq!(key("BBC ONE EAST MIDLANDS ◉"), key("BBC ONE EAST MIDLANDS ᴿᴬᵂ"));
        assert_eq!(key("BBC One"), key("BBC Oneᴴᴰ"));
        assert_eq!(quality_rank("BBC ONE EAST MIDLANDS ᴿᴬᵂ"), 3);
        assert_eq!(quality_rank("Sky Cinema ⁴ᴷ"), 4);
        assert_eq!(base_name("BBC One HD"), "BBC One");
        assert_eq!(base_name("UK: BBC One (4K)"), "UK: BBC One");
        assert_eq!(base_name("HD"), "HD");
        assert_eq!(key("Channel 1"), key("Channel One HD"));
        let s = vec!["UK:".to_string()];
        assert_eq!(merge_key("BBC One", &s), merge_key("UK: BBC One", &s));
        assert_eq!(["BBC One 4K", "BBC One HEVC", "BBC One HD", "BBC One", "BBC One SD"].map(quality_rank), [4, 3, 2, 1, 0]);
    }
    #[test] fn tags_next_to_each_other_and_inside_words() {
        assert_eq!(base_name("A HD FHD"), "A");
        assert_eq!(base_name("A HD|SD"), "A");
        assert_eq!(base_name("HDTV 1080px"), "HDTV 1080px");
    }

    fn pick(names: &[(i64, &str)], q: &[(i64, i64, i64, i64)]) -> i64 {
        let all: Vec<Source> = names.iter().map(|&(id, name)| Source { id, name }).collect();
        let q = q.iter().map(|&(id, height, bitrate, fps)| (id, Quality { height, bitrate, fps })).collect();
        best_by_quality(&all, &q).unwrap().id
    }
    #[test] fn measured_height_then_bitrate() {
        assert_eq!(pick(&[(3, "Sport"), (1, "Sport"), (2, "Sport")], &[(1, 1080, 5_000_000, 0), (2, 1080, 11_000_000, 0), (3, 720, 4_500_000, 0)]), 2);
    }
    #[test] fn unknown_falls_back_to_name_tags() { assert_eq!(pick(&[(1, "UK HD"), (2, "UK FHD")], &[]), 2) }
    #[test] fn tie_keeps_head() { assert_eq!(pick(&[(1, "A"), (2, "B")], &[]), 1) }
    #[test] fn measured_and_tagged_mix() { assert_eq!(pick(&[(1, "A"), (2, "A FHD")], &[(1, 720, 3_000_000, 0)]), 2) }
    #[test] fn unmeasured_untagged_is_tried_once() {
        let all = [(1, "BBC One 720p"), (2, "BBC One")];
        assert_eq!(pick(&all, &[]), 1);
        assert_eq!(pick(&all, &[(1, 720, 0, 0)]), 2);
        assert_eq!(pick(&all, &[(1, 720, 0, 0), (2, 1080, 0, 0)]), 2);
        assert_eq!(pick(&all, &[(1, 720, 0, 0), (2, 576, 0, 0)]), 1);
    }
    #[test] fn nothing_is_tried_over_a_known_good_picture() {
        assert_eq!(pick(&[(1, "Sky Sports Mix 4K"), (2, "Sky Sports Mix"), (3, "Sky Sports Mix FHD")], &[(1, 2160, 0, 50)]), 1);
        assert_eq!(pick(&[(1, "Mix FHD"), (2, "Mix"), (3, "Mix RAW")], &[(1, 1080, 0, 50)]), 1);
    }
    #[test] fn unmeasured_worse_tag_is_skipped() { assert_eq!(pick(&[(1, "A"), (2, "A SD")], &[(1, 720, 0, 0)]), 1) }
    #[test] fn frame_rate_after_height() {
        let all = [(1, "Sport"), (2, "Sport"), (3, "Sport")];
        assert_eq!(pick(&all, &[(1, 1080, 11_000_000, 25), (2, 1080, 5_000_000, 50), (3, 720, 0, 60)]), 2);
        assert_eq!(pick(&all, &[(1, 2160, 0, 25), (2, 1080, 0, 50), (3, 720, 0, 60)]), 1);
    }
    #[test] fn frame_rate_tag_counts() {
        assert_eq!(pick(&[(1, "Sky Sports FHD"), (2, "Sky Sports FHD 50fps")], &[]), 2);
        assert_eq!(pick(&[(1, "Sky Sports FHD"), (2, "Sky Sports FHD ⁶⁰ᶠᵖˢ")], &[]), 2);
    }
    #[test] fn uhd_versions() {
        let rows: Vec<PopularRow> = [(1, "Sky Sports Main Event HD", Some("GB")), (2, "Sky Sports Main Event UHD", Some("GB")), (3, "Sky Sports Main Event 4K", None),
            (4, "Sky Sports Main Event UHD", Some("DE")), (5, "Sky Sports Golf UHD", Some("GB")), (6, "Sky Sports Main Event FHD", Some("GB"))]
            .map(|(id, n, c): (i64, &str, Option<&str>)| PopularRow { id, name: n.into(), country: c.map(Into::into) }).into();
        assert_eq!(uhd_of(1, "Sky Sports Main Event HD", &rows, &[]), [2, 3]);
        assert!(uhd_of(2, "Sky Sports Main Event UHD", &rows, &[]).is_empty());
    }
}
