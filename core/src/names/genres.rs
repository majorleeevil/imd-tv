//! Kinds of channel, found from words in category names, channel names and guide categories (1.5's Genres.kt, without the screen rail).
use crate::model::named;
use regex::Regex;
use std::sync::LazyLock;

named!(Genre { Entertainment = "ENTERTAINMENT", Movies = "MOVIES", Sports = "SPORTS", News = "NEWS", Documentaries = "DOCUMENTARIES",
    Kids = "KIDS", Music = "MUSIC", Religion = "RELIGION", Shopping = "SHOPPING" });

// The narrow kinds first: "Kids Movies" is for kids, "Sports News" is sport, and general entertainment is what's left.
const NARROW_FIRST: [Genre; 9] = [Genre::Kids, Genre::Sports, Genre::News, Genre::Documentaries, Genre::Music, Genre::Religion, Genre::Shopping, Genre::Movies, Genre::Entertainment];

/// An upper-cased name and its words.
fn words_of(name: &str) -> (String, Vec<String>) {
    static NOT_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}]+").unwrap());
    let up = name.to_uppercase();
    let tokens = NOT_WORD.split(&up).map(str::to_string).collect();
    (up, tokens)
}

impl Genre {
    fn words(self) -> &'static [&'static str] {
        match self {
            Self::Entertainment => &["ENTERTAIN", "GENERAL", "VARIETY", "REALITY", "COMEDY", "24/7"],
            Self::Movies => &["MOVIE", "CINEMA", "FILM", "KINO", "PELICUL"],
            Self::Sports => &["SPORT", "FOOTBALL", "SOCCER", "NFL", "NBA", "NHL", "MLB", "UFC", "PPV", "F1", "CRICKET", "RUGBY", "GOLF", "TENNIS", "BOXING", "WWE", "DAZN", "FUTBOL"],
            Self::News => &["NEWS", "NOTICIAS", "NACHRICHTEN", "ACTUALIT"],
            Self::Documentaries => &["DOCU", "DOKU", "DOCS", "NATURE", "HISTORY", "SCIENCE"],
            Self::Kids => &["KID", "CHILD", "CARTOON", "JUNIOR", "KINDER", "ENFANT", "INFANTIL"],
            Self::Music => &["MUSIC", "MUSIK", "MUSIQUE"],
            Self::Religion => &["RELIGIO", "FAITH", "CHRISTIAN", "ISLAM", "GOSPEL", "CHURCH"],
            Self::Shopping => &["SHOP"],
        }
    }
    fn found_in(self, (up, tokens): &(String, Vec<String>)) -> bool {
        self.words().iter().any(|w| if w.contains('/') { up.contains(w) } else {
            // A short word ("F1", "KID") may only have one more letter.
            tokens.iter().any(|t| t.starts_with(w) && (w.len() > 3 || t.encode_utf16().count() <= w.len() + 1))
        })
    }
    /// A word of `name` starts with one of this genre's words ("UK| SPORTS HD"); 24/7 anywhere.
    pub fn matches(self, name: &str) -> bool { self.found_in(&words_of(name)) }
}

/// The one genre a channel's or category's `name` tells.
pub fn genre_of(name: &str) -> Option<Genre> {
    let w = words_of(name);
    NARROW_FIRST.into_iter().find(|g| g.found_in(&w))
}

/// The genres found in a playlist's categories `(id, name, channel count)`, each with every matching category and their channels' total.
pub fn category_genres(categories: &[(i64, &str, i64)]) -> Vec<(Genre, Vec<i64>, i64)> {
    Genre::ALL.iter().filter_map(|&g| {
        let hit: Vec<_> = categories.iter().filter(|c| g.matches(c.1)).collect();
        (!hit.is_empty()).then(|| (g, hit.iter().map(|c| c.0).collect(), hit.iter().map(|c| c.2).sum()))
    }).collect()
}

/// A programme's genre from its guide categories ("Sports event", "Movie / Drama", "Series").
pub fn programme_genre<S: AsRef<str>>(categories: &[S]) -> Option<Genre> {
    static SHOWS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(SERIES|SERIE|SERIEN|DRAMA|SOAP|SITCOM|SHOW|TALK|QUIZ|TELENOVELA)").unwrap());
    let all = categories.iter().map(AsRef::as_ref).collect::<Vec<_>>().join(" / ");
    genre_of(&all).or_else(|| SHOWS.is_match(&all).then_some(Genre::Entertainment))
}

/// A channel's genre from its programmes (`counts` by genre): the one most of them have, else a general channel. Too few = unknown.
pub fn main_genre(counts: &[i64]) -> Option<Genre> {
    let all: i64 = counts.iter().sum();
    if all < 5 { return None; }
    let (top, &n) = counts.iter().enumerate().rev().max_by_key(|x| x.1)?;
    if n * 10 >= all * 6 { Genre::ALL.get(top).copied() } else { Some(Genre::Entertainment) }
}

/// A channel for the automatic guide: `guide_genre` from its guide's programmes, `category` and `country` from its playlist category.
pub struct AutoRow { pub id: i64, pub name: String, pub category: Option<String>, pub country: Option<String>, pub guide_genre: Option<String> }

/// The automatic guide: every channel under the genre its own name tells, else what its guide mostly shows, else its playlist category's.
/// A channel none of them tells stays out. `country` "" = all, the TV's own (`home`) first.
pub fn auto_genres(rows: &[AutoRow], country: &str, home: Option<&str>) -> Vec<(Genre, Vec<i64>)> {
    let mut by_category = std::collections::HashMap::new();
    let mut found: [Vec<(i64, bool)>; 9] = Default::default(); // id, not from home
    for r in rows {
        let from = r.country.clone().or_else(|| super::countries::detect_country(&r.name));
        if !country.is_empty() && from.as_deref() != Some(country) { continue; }
        let guide = r.guide_genre.as_deref().and_then(Genre::parse);
        let genre = genre_of(&r.name)
            .or_else(|| guide.filter(|&g| g != Genre::Entertainment))
            .or_else(|| r.category.as_deref().and_then(|c| *by_category.entry(c).or_insert_with(|| genre_of(c))))
            .or(guide);
        if let Some(g) = genre { found[g as usize].push((r.id, from.as_deref() != home)); }
    }
    Genre::ALL.iter().zip(found).filter(|x| !x.1.is_empty()).map(|(&g, mut l)| {
        l.sort_by_key(|x| x.1);
        (g, l.into_iter().map(|x| x.0).collect())
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Genre::*;

    #[test] fn words_match() {
        for (g, n) in [(Sports, "UK| SPORTS HD"), (Sports, "NFL Game Pass"), (Kids, "Kids & Family"), (Entertainment, "24/7 Sitcoms"), (News, "DE: Nachrichten")] { assert!(g.matches(n), "{n}") }
        assert!(!Kids.matches("Kidderminster Local"));
        assert!(!Sports.matches("UK| General"));
    }
    #[test] fn category_genres_sum_counts() {
        assert_eq!(category_genres(&[(1, "UK Sports", 10), (2, "US Sports", 10), (3, "UK News", 10)]), [(Sports, vec![1, 2], 20), (News, vec![3], 10)]);
    }
    #[test] fn auto_guide_sorts_by_name_then_guide_then_category() {
        let r = |id, name: &str, cat: Option<&str>, country: Option<&str>, guide: Option<Genre>| AutoRow {
            id, name: name.into(), category: cat.map(Into::into), country: country.map(Into::into), guide_genre: guide.map(|g| g.name().into()) };
        let gb = Some("GB");
        let rows = [r(1, "Sky Sports News", Some("UK| NEWS"), gb, None), r(2, "Discovery", Some("UK| GENERAL"), gb, Some(Documentaries)), r(3, "Dave", Some("UK| GENERAL"), gb, None),
            r(4, "ESPN", Some("US| SPORTS"), Some("US"), None), r(5, "BT One", Some("UK| SPORTS"), gb, Some(Entertainment)), r(6, "Mystery", Some("UK| OTHER"), gb, None), r(7, "DE: Kinderkanal", None, None, None)];
        assert_eq!(auto_genres(&rows, "", Some("US")), [(Entertainment, vec![3]), (Sports, vec![4, 1, 5]), (Documentaries, vec![2]), (Kids, vec![7])]);
        assert_eq!(auto_genres(&rows, "US", gb), [(Sports, vec![4])]);
        assert_eq!(auto_genres(&rows, "DE", None), [(Kids, vec![7])]);
    }
    #[test] fn guide_genres() {
        let p = |c: &[&str]| programme_genre(c);
        assert_eq!([p(&["Sports event"]), p(&["Movie / Drama"]), p(&["Series"]), p(&["Children's", "Movie"]), p(&["Weather"])], [Some(Sports), Some(Movies), Some(Entertainment), Some(Kids), None]);
        let counts = |p: &[(Genre, i64)]| { let mut a = [0i64; 9]; for &(g, n) in p { a[g as usize] = n } a };
        assert_eq!(main_genre(&counts(&[(Sports, 8), (News, 2)])), Some(Sports));
        assert_eq!(main_genre(&counts(&[(Movies, 4), (News, 4)])), Some(Entertainment));
        assert_eq!(main_genre(&counts(&[(Movies, 4)])), None);
    }
}
