//! Keys a person can choose (Settings › Keyboard). keys.rs knows an action by its usual key; a chosen key is turned into that one first.
use crate::{tr::tr, ui::{App, Row, button, header, info}};
use imd_core::settings::Settings;
use slint::platform::Key;
use std::{cell::Cell, rc::Rc};

/// `full`: only over full-screen video; elsewhere its key does what it does in a list.
struct Act { id: &'static str, name: &'static str, keys: &'static [&'static str], full: bool }
const fn act(id: &'static str, name: &'static str, keys: &'static [&'static str], full: bool) -> Act { Act { id, name, keys, full } }
const WATCHING: usize = 12;
const ACTS: [Act; 21] = [
    act("PAUSE", "Play or Pause", &["Space"], true), act("FULL", "Full Screen", &["F", "F11"], false), act("PREVIOUS", "Previous Channel", &["Page Up"], true), act("NEXT", "Next Channel", &["Page Down"], true),
    act("LOUDER", "Volume Up", &["+", "="], false), act("QUIETER", "Volume Down", &["-"], false), act("MUTE", "Sound On or Off", &["M"], false), act("TRACKS", "Sound, Subtitles and Picture", &["C"], true),
    act("GUIDE", "TV Guide over the Picture", &["G"], false), act("REWIND", "Rewind Live TV", &[","], true), act("FASTER", "Fast-forward Live TV", &["."], true), act("STOP", "Stop", &["S"], false),
    act("HOME", "Home", &["Ctrl+0"], false), act("LIVE", "Live", &["Ctrl+1"], false), act("MOVIES", "Movies", &["Ctrl+2"], false), act("SERIES", "Series", &["Ctrl+3"], false), act("SPORTS", "SportsHub", &["Ctrl+4"], false),
    act("SEARCH", "Search", &["Ctrl+5", "Ctrl+F", "F3"], false), act("SETTINGS", "Settings", &["Ctrl+6", "Ctrl+,"], false), act("RECORDINGS", "Recordings", &["Ctrl+7"], false), act("QUIT", "Close the App", &["Ctrl+Q"], false),
];
const NAMED: [(Key, &str); 14] = [(Key::PageUp, "Page Up"), (Key::PageDown, "Page Down"), (Key::F1, "F1"), (Key::F2, "F2"), (Key::F3, "F3"), (Key::F4, "F4"), (Key::F5, "F5"), (Key::F6, "F6"), (Key::F7, "F7"), (Key::F8, "F8"), (Key::F9, "F9"), (Key::F10, "F10"), (Key::F11, "F11"), (Key::F12, "F12")];

/// What a key is called; none for those that can't be chosen: they move through lists, or are only held.
fn name(text: &str, ctrl: bool) -> Option<String> {
    let c = text.chars().next()?;
    let n = match NAMED.iter().find(|n| char::from(n.0) == c) {
        Some(n) => n.1.into(),
        None if c == ' ' => "Space".into(),
        // Slint's other keys without a letter are in the private use area.
        None if c.is_control() || c.is_whitespace() || ('\u{e000}'..='\u{f8ff}').contains(&c) || c.is_ascii_digit() && !ctrl => return None,
        None => c.to_uppercase().collect(),
    };
    Some(if ctrl { format!("Ctrl+{n}") } else { n })
}
/// The key of that name, as Slint gives it.
fn typed(n: &str) -> (String, bool) {
    let (n, ctrl) = n.strip_prefix("Ctrl+").map_or((n, false), |n| (n, true));
    (NAMED.iter().find(|x| x.1 == n).map_or_else(|| if n == "Space" { " ".into() } else { n.to_lowercase() }, |x| char::from(x.0).to_string()), ctrl)
}
/// Kept as "MUTE:K"; "MUTE" alone: no key; several are apart by a tab. Not there: the usual ones.
fn keys(s: &Settings, a: &Act) -> Vec<String> {
    match s.words("shortcuts").iter().find(|w| w.split(':').next() == Some(a.id)) { Some(w) => w.split_once(':').map_or(vec![], |w| w.1.split('\t').map(Into::into).collect()), None => a.keys.iter().map(|k| k.to_string()).collect() }
}
fn keep(s: &mut Settings, a: &Act, k: &[String]) {
    let mut l = s.words("shortcuts");
    l.retain(|w| w.split(':').next() != Some(a.id));
    if k != a.keys { l.push(if k.is_empty() { a.id.into() } else { format!("{}:{}", a.id, k.join("\t")) }); }
    s.set("shortcuts", l);
}
/// `k` for that action only; whose it was.
fn give(s: &mut Settings, i: usize, k: Vec<String>) -> Vec<&'static str> {
    let mut from = vec![];
    for a in ACTS.iter().filter(|a| a.id != ACTS[i].id) {
        let (had, mut l) = (keys(s, a), keys(s, a));
        l.retain(|x| !k.contains(x));
        if l != had { keep(s, a, &l); from.push(a.name); }
    }
    keep(s, &ACTS[i], &k);
    from
}
/// The key keys.rs is to see for the one pressed; none: its action has another key now.
pub fn usual(s: &Settings, text: &str, ctrl: bool, full: bool) -> Option<(String, bool)> {
    let same = Some((text.to_string(), ctrl));
    let Some(n) = name(text, ctrl) else { return same };
    let here = || ACTS.iter().filter(|a| full || !a.full);
    if let Some(a) = here().find(|a| keys(s, a).contains(&n)) { return if a.keys.contains(&n.as_str()) { same } else { Some(typed(a.keys[0])) }; }
    if here().any(|a| a.keys.contains(&n.as_str())) { None } else { same }
}

thread_local! { static ASKED: Cell<Option<(u64, usize)>> = const { Cell::new(None) }; }
pub fn rows(s: &Settings) -> Vec<Row> {
    let row = |i: usize| button(ACTS[i].name, "", Some(keys(s, &ACTS[i]).join("  ·  ")).filter(|k| !k.is_empty()).unwrap_or("None".into()), move |a| ask(a, i));
    let mut l = vec![header("Shortcuts"), info("Choose one, then press its new key. The arrows, Enter, Esc, the numbers and the menu key always do the same.")];
    l.extend((0..WATCHING).map(row));
    l.push(header("Open a Page"));
    l.extend((WATCHING..ACTS.len()).map(row));
    l.extend([header("Reset"), button("Reset Shortcuts", "Every shortcut back to its usual key", "", |a| a.change(|s| s.reset(&["shortcuts"])))]);
    l
}
fn ask(a: &Rc<App>, i: usize) {
    let d = a.ask(ACTS[i].name, vec![info("Press the new key, by itself or with Ctrl."),
        button("Usual Key", "", ACTS[i].keys.join("  ·  "), move |a| done(a, i, ACTS[i].keys.iter().map(|k| k.to_string()).collect())),
        button("No Key", "", "", move |a| done(a, i, vec![])), button("Cancel", "", "", |a| a.cancel_dialog())]);
    ASKED.set(Some((d, i)));
}
fn done(a: &Rc<App>, i: usize, k: Vec<String>) {
    a.close_dialog();
    let mut from = vec![];
    a.change(|s| from = give(s, i, k));
    if !from.is_empty() { a.say(format!("{}: {}", tr("No longer the key for"), from.iter().map(|n| tr(n)).collect::<Vec<_>>().join(", "))); }
}
/// A key pressed while the question for a new one is open; false: not for it.
pub fn pressed(a: &Rc<App>, text: &str, ctrl: bool) -> bool {
    let Some((d, i)) = ASKED.get() else { return false };
    let Some(n) = name(text, ctrl).filter(|_| a.dialog_id() == Some(d)) else { return false };
    if !ACTS[i].full && matches!(n.as_str(), "Space" | "Page Up" | "Page Down") { a.say("That key moves through the lists. Pick another"); } else { done(a, i, vec![n]); }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(id: &str) -> usize { ACTS.iter().position(|a| a.id == id).unwrap() }
    fn is(t: &str, ctrl: bool) -> Option<(String, bool)> { Some((t.into(), ctrl)) }

    #[test] fn usual_keys_are_all_different_and_can_be_typed() {
        let all: Vec<_> = ACTS.iter().flat_map(|a| a.keys).collect();
        for (i, k) in all.iter().enumerate() {
            assert!(!all[..i].contains(k), "{k}");
            let (t, ctrl) = typed(k);
            assert_eq!(name(&t, ctrl).as_deref(), Some(**k));
            assert_eq!(usual(&Settings::default(), &t, ctrl, true), Some((t, ctrl)));
        }
    }
    #[test] fn a_chosen_key_stands_for_the_usual_one() {
        let mut s = Settings::default();
        assert!(give(&mut s, at("MUTE"), vec!["K".into()]).is_empty());
        assert_eq!((usual(&s, "k", false, false), usual(&s, "K", false, false), usual(&s, "m", false, false), usual(&s, "k", true, false)), (is("m", false), is("m", false), None, is("k", true)));
        // Taken from an action with two keys, which keeps the other.
        assert_eq!(give(&mut s, at("PAUSE"), vec!["F".into()]), ["Full Screen"]);
        assert_eq!(keys(&s, &ACTS[at("FULL")]), ["F11"]);
        assert_eq!((usual(&s, "f", false, true), usual(&s, "f", false, false), usual(&s, " ", false, true), usual(&s, " ", false, false)), (is(" ", false), None, None, is(" ", false)));
        give(&mut s, at("HOME"), vec!["Ctrl+:".into()]);
        assert_eq!((usual(&s, ":", true, false), usual(&s, "0", true, false)), (is("0", true), None));
        give(&mut s, at("STOP"), vec![]);
        assert_eq!((keys(&s, &ACTS[at("STOP")]).len(), usual(&s, "s", false, false)), (0, None));
        for id in ["MUTE", "PAUSE", "FULL", "HOME", "STOP"] { let k = ACTS[at(id)].keys.iter().map(|k| k.to_string()).collect(); give(&mut s, at(id), k); }
        assert!(s.words("shortcuts").is_empty());
    }
    #[test] fn keys_of_the_lists_cant_be_chosen() {
        for k in [Key::UpArrow, Key::Return, Key::Escape, Key::Backspace, Key::Tab, Key::Menu, Key::Control, Key::Home] { assert_eq!(name(&char::from(k).to_string(), false), None, "{k:?}"); }
        assert_eq!((name("5", false), name("5", true).as_deref()), (None, Some("Ctrl+5")));
    }
}
