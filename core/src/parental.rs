//! Parental controls (1.5's Parental.kt): age ratings, the PIN hash, and what is locked now.
use crate::names::display_name::trim;
use crate::settings::{Settings, UnlockFor};
use base64::{Engine, engine::general_purpose::STANDARD};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::LazyLock;

/// Age of an XMLTV `<rating><value>` ("12A", "PG", "TV-14", "FSK 16", "+18"); none = unrated or unknown.
pub fn age_of(rating: Option<&str>) -> Option<i64> {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new("[0-9]{1,2}").unwrap());
    let r = trim(rating?).to_uppercase();
    let named = match r.as_str() {
        "U" | "UC" | "G" | "TV-Y" | "TV-G" => Some(0),
        "PG" | "TV-PG" => Some(8),
        "PG-13" => Some(13),
        "TV-14" => Some(14),
        "R" | "TV-MA" => Some(17),
        "NC-17" | "R18" | "X" => Some(18),
        _ => None,
    };
    named.or_else(|| NUMBER.find(&r)?.as_str().parse().ok().filter(|&a| a <= 21))
}

// Salted SHA-256 repeated: what the TV app stores, so a PIN set there works here.
fn derive(secret: &str, salt: &[u8]) -> Vec<u8> {
    // Typed on a TV keyboard: case and surrounding spaces don't count.
    let s = trim(secret).to_lowercase();
    let mut h = Sha256::new().chain_update(salt).chain_update(s).finalize();
    for _ in 0..20_000 { h = Sha256::new().chain_update(h).chain_update(salt).finalize(); }
    h.to_vec()
}

/// The PIN and backup word are stored only like this: `salt:hash`.
pub fn pin_hash(secret: &str) -> crate::Result<String> {
    let mut salt = [0; 16];
    getrandom::fill(&mut salt).map_err(|_| crate::Error::data("This computer gave no random numbers"))?;
    Ok(format!("{}:{}", STANDARD.encode(salt), STANDARD.encode(derive(secret, &salt))))
}

pub fn pin_matches(secret: &str, stored: Option<&str>) -> bool {
    let Some((salt, hash)) = stored.and_then(|s| s.split_once(':')) else { return false };
    let (Ok(salt), Ok(hash)) = (STANDARD.decode(salt), STANDARD.decode(hash)) else { return false };
    let mine = derive(secret, &salt);
    // Every byte is looked at, so the time taken says nothing.
    mine.len() == hash.len() && mine.iter().zip(&hash).fold(0, |d, (a, b)| d | (a ^ b)) == 0
}

/// Whether content needs the PIN at all: in a locked category, rated at the limit or above, or unrated with "Lock content with no rating".
pub fn parental_locked(s: &Settings, category_locked: bool, age: Option<i64>) -> bool {
    s.parental_on && s.parental_pin.is_some() && (category_locked || age.map_or(s.lock_unrated, |a| a >= s.age_limit.age()))
}

/// What the PIN has opened since the app started, as "Ask for the PIN" says.
#[derive(Default)]
pub struct Unlocks { app_open: bool, open_until: HashMap<String, i64> }

impl Unlocks {
    /// Whether `locked` content `key` needs the PIN now.
    pub fn needs_pin(&self, s: &Settings, locked: bool, key: &str, now_ms: i64) -> bool {
        locked && match s.unlock_for {
            UnlockFor::App => !self.app_open,
            UnlockFor::Programme => self.open_until.get(key).is_none_or(|&t| t <= now_ms),
            UnlockFor::EveryTime => true,
        }
    }
    /// The PIN was given for `key`; `until` is where a per-programme unlock ends.
    pub fn unlock(&mut self, s: &Settings, key: &str, until: i64) {
        match s.unlock_for {
            UnlockFor::App => self.app_open = true,
            UnlockFor::Programme => { self.open_until.insert(key.into(), until); }
            UnlockFor::EveryTime => {}
        }
    }
    /// Leaving the app ends an "until the app closes" unlock.
    pub fn relock(&mut self) { *self = Self::default(); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{AgeLimit, Settings, UnlockFor};

    #[test] fn ratings_to_ages() {
        for (r, a) in [("12A", 12), ("PG", 8), ("TV-14", 14), ("FSK 16", 16), ("+18", 18), ("U", 0)] { assert_eq!(age_of(Some(r)), Some(a), "{r}") }
        for r in [None, Some(""), Some("Unrated"), Some("99")] { assert_eq!(age_of(r), None, "{r:?}") }
    }
    #[test] fn pin_hash_matches_only_itself() {
        let h = pin_hash("1234").unwrap();
        assert!(!h.contains("1234"));
        assert!(pin_matches("1234", Some(&h)) && !pin_matches("1235", Some(&h)) && !pin_matches("1234", None));
        assert!(pin_matches(" Rabbit ", Some(&pin_hash("rabbit").unwrap())));
        for bad in ["", "abc", "a:b:c", "!!:??"] { assert!(!pin_matches("1234", Some(bad))) }
    }
    /// Made with the Kotlin's algorithm outside this code: salt 0..16.
    #[test] fn reads_the_kotlin_hashes() {
        assert!(pin_matches("1234", Some("AAECAwQFBgcICQoLDA0ODw==:ynEDXu3YsSXy44vBkvgSWlItZqZh7VXV/ze6PkRe4D4=")));
        assert!(pin_matches("  Rabbit HUTCH É ", Some("AAECAwQFBgcICQoLDA0ODw==:m+X7wVyu2A96bW6G8PP1gqoqNO0jPzAajyY6xizYqo8=")));
    }
    fn settings() -> Settings { Settings { parental_on: true, parental_pin: Some("x:y".into()), age_limit: AgeLimit::A12, ..Default::default() } }
    #[test] fn locked_from_the_limit_up_or_by_category() {
        let s = settings();
        assert!(parental_locked(&s, false, Some(12)));
        assert!(!parental_locked(&s, false, Some(8)));
        assert!(!parental_locked(&s, false, None));
        let unrated = Settings { lock_unrated: true, ..s.clone() };
        assert!(parental_locked(&unrated, false, None) && !parental_locked(&unrated, false, Some(8)));
        assert!(parental_locked(&s, true, None));
        assert!(!parental_locked(&Settings { parental_on: false, ..s }, true, Some(18)));
    }
    #[test] fn unlocks_last_as_long_as_chosen() {
        let mut u = Unlocks::default();
        let with = |unlock_for| Settings { unlock_for, ..settings() };
        let (app, each, programme) = (with(UnlockFor::App), with(UnlockFor::EveryTime), with(UnlockFor::Programme));
        assert!(!u.needs_pin(&app, false, "a", 0));
        assert!(u.needs_pin(&app, true, "a", 0));
        u.unlock(&each, "a", 100);
        assert!(u.needs_pin(&each, true, "a", 0));
        u.unlock(&programme, "a", 100);
        assert!(!u.needs_pin(&programme, true, "a", 99) && u.needs_pin(&programme, true, "a", 100) && u.needs_pin(&programme, true, "b", 0));
        u.unlock(&app, "a", 0);
        assert!(!u.needs_pin(&app, true, "b", 999));
        u.relock();
        assert!(u.needs_pin(&app, true, "a", 0) && u.needs_pin(&programme, true, "a", 99));
    }
}
