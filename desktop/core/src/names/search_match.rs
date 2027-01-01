//! How a search matches and orders names (1.5's SearchMatch.kt).
use regex::Regex;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

/// NFKC (small-letter tags ᴴᴰ become HD) then lower case. Accents stay: `tele` doesn't find `Télé`.
pub fn fold_for_search(s: &str) -> String {
    if s.is_ascii() { s.to_ascii_lowercase() } else { s.nfkc().collect::<String>().to_lowercase() }
}

/// Folded words of the query; empty for a blank query (which searches nothing).
pub fn query_words(q: &str) -> Vec<String> {
    static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
    SPACES.split(&fold_for_search(q)).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

/// Every word appears somewhere in `folded`, in any order.
pub fn matches_all(folded: &str, words: &[String]) -> bool { words.iter().all(|w| folded.contains(w.as_str())) }

pub struct Hit<T> { pub item: T, pub folded: String, pub number: Option<i64> }

/// Names starting with the first word first, then by folded name (in Java's order of UTF-16 units), then by number (none last).
pub fn rank<T>(mut hits: Vec<Hit<T>>, words: &[String]) -> Vec<T> {
    let first = words.first().map_or("", String::as_str);
    hits.sort_by(|a, b| (!a.folded.starts_with(first)).cmp(&!b.folded.starts_with(first))
        .then_with(|| a.folded.encode_utf16().cmp(b.folded.encode_utf16()))
        .then_with(|| a.number.unwrap_or(i64::MAX).cmp(&b.number.unwrap_or(i64::MAX))));
    hits.into_iter().map(|h| h.item).collect()
}

/// Up to `cap` items, each list (playlist) getting its turn, so one big playlist doesn't fill the results.
pub fn share<T: Clone>(lists: &[Vec<T>], cap: usize) -> Vec<T> {
    let mut take = vec![0; lists.len()];
    let mut left = cap;
    while left > 0 {
        let open: Vec<usize> = (0..lists.len()).filter(|&i| take[i] < lists[i].len()).collect();
        if open.is_empty() { break; }
        for i in open { if left > 0 { take[i] += 1; left -= 1; } }
    }
    lists.iter().zip(take).flat_map(|(l, n)| l[..n].iter().cloned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn has(text: &str, q: &str) -> bool { matches_all(&fold_for_search(text), &query_words(q)) }

    #[test] fn fold_matches_small_letters() { assert!(has("UK: SKY ᴴᴰ ³⁸⁴⁰ᴾ", "hd 3840p")); assert!(!has("Télé", "tele")) }
    #[test] fn words_any_order() { assert!(has("4K-TOP - A Minecraft Movie (2025)", "minecraft 4k")); assert!(!has("4K-TOP - A Minecraft Movie (2025)", "minecraft 8k")) }
    #[test] fn blank_query_returns_nothing() {
        assert!(query_words("   ").is_empty());
        assert!(query_words("").is_empty());
        assert_eq!(query_words(" B "), ["b"]);
    }
    fn hit(item: &str, folded: String, number: Option<i64>) -> Hit<&str> { Hit { item, folded, number } }
    #[test] fn rank_starts_with_first() {
        let hits = ["Sky News", "BBC Sky", "Sky Atlantic"].map(|s| hit(s, fold_for_search(s), None)).into();
        assert_eq!(rank(hits, &query_words("sky")), ["Sky Atlantic", "Sky News", "BBC Sky"]);
    }
    #[test] fn rank_by_number_on_tie() {
        let hits = [("two", Some(2)), ("none", None), ("one", Some(1))].map(|(i, n)| hit(i, "bbc one".into(), n)).into();
        assert_eq!(rank(hits, &query_words("bbc")), ["one", "two", "none"]);
    }
    #[test] fn every_playlist_gets_places_in_the_results() {
        let list = |p: &str, n: usize| (0..n).map(|i| format!("{p}{i}")).collect::<Vec<_>>();
        let (a, b, c) = (list("a", 90), list("b", 80), list("c", 2));
        let r = share(&[a.clone(), b.clone(), c.clone()], 50);
        assert_eq!(["a", "b", "c"].map(|k| r.iter().filter(|x| x.starts_with(k)).count()), [24, 24, 2]);
        assert_eq!(r[0], "a0");
        assert_eq!(share(&[a.clone()], 50), a[..50]);
        assert_eq!(share(&[c.clone(), vec![]], 50), c);
    }
}
