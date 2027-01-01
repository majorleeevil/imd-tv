//! Titles as subtitle sites and TMDB name them (1.5's subtitleQuery).
use regex::Regex;
use std::sync::LazyLock;

/// A film's or series' name without its tags ("EN - ", "|EN| ", "4K-NF - "), its "(2020)" and what follows (" HEVC"), and a last "(Original title)".
pub fn plain_title(name: &str) -> String {
    // The separator needs a space after it, so "WALL-E" keeps its dash.
    static TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:\|[^|]{1,6}\||\[[^\]]{1,6}\]|(?:[A-Z0-9+]{2,4}[\s-]+)*[A-Z0-9+]{2,4}\s*[-:|]\s+)\s*").unwrap());
    static LAST_BRACKET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\([^()]*\)\s*$").unwrap());
    static QUALITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?:\s+(?:HEVC|H\.?265|x265|4K|UHD|HDR|FHD|HD|SD|\d{3,4}p))+\s*$").unwrap());
    let mut t = year_at(name).map_or(name, |i| name[..i].trim_end());
    while let Some(m) = TAGS.find(t) { t = &t[m.end()..]; }
    if t.trim_end().ends_with(')') && let Some(m) = LAST_BRACKET.find(t) { t = &t[..m.start()]; }
    if let Some(m) = QUALITY.find(t) { t = &t[..m.start()]; }
    t.trim().into()
}
/// Where the "(2010)" or "[2010]" (1900 to 2099) in `name` starts.
fn year_at(name: &str) -> Option<usize> {
    name.as_bytes().windows(6).position(|w| matches!(w[0], b'(' | b'[') && matches!(w[5], b')' | b']') && matches!(&w[1..3], b"19" | b"20") && w[3].is_ascii_digit() && w[4].is_ascii_digit())
}
pub fn year_in(name: &str) -> Option<i64> { name[year_at(name)? + 1..][..4].parse().ok() }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn names_are_cleaned() {
        for (name, plain) in [("EN - The Matrix (1999)", "The Matrix"), ("|UK| Dune Part Two [2024]", "Dune Part Two"), ("Up", "Up"), ("4K: Alien", "Alien"), ("4K-NF - Udta Teer (2026)", "Udta Teer"), ("4K TOP - Movie Name", "Movie Name"),
            ("D+ - Diary of a Wimpy Kid: The Last Straw (2025)", "Diary of a Wimpy Kid: The Last Straw"), ("NF - Spiderhead  (2022) HEVC", "Spiderhead"), ("4K-NF - Crappy Birthday to You (Felicidades) (2026)", "Crappy Birthday to You"),
            ("WALL-E", "WALL-E"), ("Mission: Impossible", "Mission: Impossible"), ("", ""), ("Télé (", "Télé ("), ("Heat 1080p HD", "Heat")] { assert_eq!(plain_title(name), plain, "{name}"); }
        assert_eq!((year_in("Heat [1995]"), year_in("Heat 1995"), year_in("é(20é9)")), (Some(1995), None, None));
    }
}
