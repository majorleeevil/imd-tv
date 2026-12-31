//! The keyboard. Slint gives every key that no text field took; which part of the screen it means is decided here.
use crate::{Page, RowKind, Zone, ui::{App, Form}};
use slint::platform::Key;
use std::rc::Rc;

/// Ctrl+1 to Ctrl+6, whatever order the bar has.
const TABS: [Page; 6] = [Page::Live, Page::Movies, Page::Series, Page::Sports, Page::Search, Page::Settings];
fn tabs(a: &App) -> Vec<Page> { crate::look::tabs(&a.settings()).into_iter().map(|t| t.1).collect() }
/// The highlight on another tab; it opens after a rest, if that is set.
fn tab(a: &Rc<App>, by: i32) {
    thread_local! { static REST: slint::Timer = slint::Timer::default(); }
    let (w, l) = (a.win(), tabs(a));
    let to = (w.get_tab() + by).clamp(0, l.len() as i32 - 1);
    w.set_tab(to);
    if !a.settings().on("topMenuOpenOnHighlight") || matches!(l[to as usize], Page::Search | Page::Settings) { return REST.with(|t| t.stop()); }
    let page = l[to as usize];
    REST.with(|t| t.start(slint::TimerMode::SingleShot, std::time::Duration::from_millis(500), move || if let Some(a) = crate::ui::app() {
        let w = a.win();
        if w.get_zone() != Zone::Top || w.get_tab() != to || w.get_page() == page || w.get_dialog() || w.get_menu() { return; }
        a.go(page);
        w.set_tab(to);
        w.set_zone(Zone::Top);
    }));
}

/// Keys that move a list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Go { Up, Down, Left, Right, PageUp, PageDown, Home, End, Enter, Back, Menu, Other(char) }
pub fn go_of(text: &str, shift: bool) -> Option<Go> {
    let c = text.chars().next()?;
    let is = |k: Key| char::from(k) == c;
    Some(if is(Key::UpArrow) { Go::Up } else if is(Key::DownArrow) { Go::Down } else if is(Key::LeftArrow) { Go::Left } else if is(Key::RightArrow) { Go::Right } else if is(Key::PageUp) { Go::PageUp } else if is(Key::PageDown) { Go::PageDown }
        else if is(Key::Home) { Go::Home } else if is(Key::End) { Go::End } else if is(Key::Return) { Go::Enter } else if is(Key::Escape) || is(Key::Backspace) || is(Key::Back) { Go::Back } else if is(Key::Menu) || is(Key::F10) && shift { Go::Menu } else { Go::Other(c) })
}

/// Where a list's highlight goes; none = the key doesn't move it.
fn moved(g: Go, at: i32, len: i32, page: i32) -> Option<i32> {
    let to = match g { Go::Up => at - 1, Go::Down => at + 1, Go::PageUp => at - page, Go::PageDown => at + page, Go::Home => 0, Go::End => len - 1, _ => return None };
    Some(to.clamp(0, (len - 1).max(0)))
}

/// Up and down a form. `focus` puts the highlight on a row, `true` when it is a field to type in.
pub fn form(f: &Form, at: i32, g: Go, act: impl Fn(i32, i32), focus: impl Fn(i32, bool)) -> bool {
    let to = match g {
        Go::Up => f.next(at, -1), Go::Down => f.next(at, 1), Go::Home => Some(f.first()), Go::End => f.next(f.len(), -1),
        Go::PageUp => (0..8).try_fold(at, |i, _| f.next(i, -1).ok_or(i)).map_or_else(Some, Some), Go::PageDown => (0..8).try_fold(at, |i, _| f.next(i, 1).ok_or(i)).map_or_else(Some, Some),
        Go::Enter | Go::Other(' ') => { if f.kind(at) == Some(RowKind::Field) { focus(at, true); } else { act(at, 0); } return true; }
        Go::Left | Go::Right if matches!(f.kind(at), Some(RowKind::Choice | RowKind::Switch)) => { act(at, if g == Go::Left { -1 } else { 1 }); return true; }
        _ => return false,
    };
    if let Some(i) = to.filter(|&i| i >= 0 && i != at) { focus(i, f.kind(i) == Some(RowKind::Field)); return true; }
    // At the end already: the caller decides where up goes.
    g != Go::Up
}

pub fn key(a: &Rc<App>, text: &str, ctrl: bool, shift: bool) -> bool {
    let w = a.win();
    let Some(g) = go_of(text, shift) else { return false };
    a.touched.set(std::time::Instant::now());
    if w.get_menu() {
        match g {
            Go::Back | Go::Left => a.close_menu(),
            Go::Enter | Go::Other(' ') => a.menu_act(w.get_menu_current()),
            _ => { if let Some(i) = moved(g, w.get_menu_current(), a.menu_len(), 8) { w.set_menu_current(i); } }
        }
        return true;
    }
    if w.get_dialog() {
        if g == Go::Back { a.cancel_dialog(); return true; }
        a.dialog_key(g);
        return true;
    }
    let c = if let Go::Other(c) = g { c.to_ascii_lowercase() } else { '\0' };
    let is = |k: Key| text.starts_with(char::from(k));
    if ctrl && c == 'q' { let _ = slint::quit_event_loop(); return true; }
    if ctrl && c == 'f' || is(Key::F3) { a.go(Page::Search); return true; }
    if ctrl && c == ',' { a.go(Page::Settings); return true; }
    if ctrl && let Some(i) = c.to_digit(10).filter(|i| (1..=6).contains(i)) { let p = TABS[i as usize - 1]; if tabs(a).contains(&p) { a.go(p); } return true; }
    if ctrl { return false; }
    if a.play.anything() {
        match c { 'm' => { a.play.mute(a); return true; } '+' | '=' => { a.play.louder(a, 5); return true; } '-' => { a.play.louder(a, -5); return true; } _ => {} }
        if is(Key::F11) || c == 'f' { a.play.full(a, !w.get_full()); return true; }
        if c == 's' { a.play.stop(a); return true; }
        if c == 'g' && w.get_full() && a.play.is_live() && w.get_page() == Page::Live { w.set_guide_over(!w.get_guide_over()); w.set_zone(Zone::Main); return true; }
    }
    if c.is_ascii_digit() && (w.get_page() == Page::Live && (!w.get_full() || a.play.is_live()) || w.get_page() == Page::Sports && w.get_full()) { a.play.digit(a, c); return true; }
    if g == Go::Back && a.play.undial(a) || g == Go::Enter && a.play.dial(a) { return true; }
    if w.get_full() && !w.get_guide_over() { return full(a, g, c); }
    if g == Go::Back && w.get_guide_over() { w.set_guide_over(false); return true; }
    match w.get_zone() {
        Zone::Top => {
            match g {
                Go::Left => tab(a, -1),
                Go::Right => tab(a, 1),
                Go::Enter | Go::Other(' ') => if let Some(p) = tabs(a).get(w.get_tab() as usize) { a.go(*p) },
                Go::Down | Go::Back => w.set_zone(Zone::Main),
                _ => return false,
            }
            true
        }
        Zone::Rail => rail(a, g),
        Zone::Main => main(a, g, c),
    }
}

fn full(a: &Rc<App>, g: Go, c: char) -> bool {
    let live = a.play.is_live();
    match g {
        Go::PageUp if live => a.play.zap(a, -1),
        Go::PageDown if live => a.play.zap(a, 1),
        Go::Up if live => arrow(a, "UP"),
        Go::Down if live => arrow(a, "DOWN"),
        Go::Left if live => arrow(a, "LEFT"),
        Go::Right if live => arrow(a, "RIGHT"),
        Go::Left | Go::Right if !a.play.controls() && !a.settings().on("arrowsSkip") => a.play.wake(a),
        Go::Up => a.play.louder(a, 5),
        Go::Down => a.play.louder(a, -5),
        Go::Left => a.play.skip(a, -1),
        Go::Right => a.play.skip(a, 1),
        Go::Enter => if a.play.controls() && !live { a.play.pause(a) } else { a.play.wake(a) },
        Go::Back if live && a.settings().on("backLastChannel") && a.play.flip(a) => {}
        Go::Back => if a.play.controls() && live { a.play.hide_controls(a); a.play.full(a, false) } else { a.play.full(a, false) },
        Go::Menu => a.play.menu(a, (60.0, 90.0)),
        Go::Other(' ') => a.play.pause(a),
        _ if c == 'c' => a.play.tracks(a, (60.0, 90.0)),
        _ => return false,
    }
    true
}

/// An arrow over full-screen live TV.
fn arrow(a: &Rc<App>, key: &str) {
    let w = a.win();
    let over = |z| { if w.get_page() == Page::Live { w.set_guide_over(true); w.set_zone(z); if z == Zone::Rail { w.invoke_show_rail(w.get_rail_current()); } } };
    match crate::settings::arrow(&a.settings(), key) {
        "CHANNEL_PREV" => a.play.zap(a, -1), "CHANNEL_NEXT" => a.play.zap(a, 1),
        "WATCHED_BACK" => if !a.play.watched(a, -1) { a.play.wake(a) }, "WATCHED_FORWARD" => if !a.play.watched(a, 1) { a.play.wake(a) },
        "GUIDE" | "CHANNEL_LIST" => over(Zone::Main), "CATEGORIES" => over(Zone::Rail), "INFO" => a.play.wake(a), "SETTINGS" => a.go(Page::Settings), "MULTI_WATCH" => a.say("Multi-Watch isn't in the desktop app yet"),
        _ => {}
    }
}

/// Up from the first row.
pub fn to_top(a: &Rc<App>) { let w = a.win(); w.set_tab(tabs(a).iter().position(|p| *p == w.get_page()).unwrap_or(0) as i32); w.set_zone(Zone::Top); }

fn rail(a: &Rc<App>, g: Go) -> bool {
    let w = a.win();
    if w.get_page() == Page::Settings {
        let at = w.get_section();
        if g == Go::Up && at == 0 { to_top(a); return true; }
        if let Some(i) = moved(g, at, crate::settings::SECTIONS.len() as i32, 5) { a.pages.pick(a, i); w.invoke_show_section(i); return true; }
        return match g { Go::Right | Go::Enter => { w.set_zone(Zone::Main); if a.pages.form.kind(w.get_settings_current()).is_none() { w.set_settings_current(a.pages.form.first()); } true } Go::Back => { a.go(Page::Live); true } _ => false };
    }
    let (at, rows) = (w.get_rail_current(), w.get_rail_rows());
    use slint::Model;
    let len = rows.row_count() as i32;
    let heading = |i: i32| rows.row_data(i as usize).is_some_and(|r| r.header);
    if g == Go::Up && (at..len).len() as i32 == len { to_top(a); return true; }
    if let Some(mut i) = moved(g, at, len, 10) {
        let by = if i < at { -1 } else { 1 };
        while heading(i) && (0..len).contains(&(i + by)) { i += by; }
        if !heading(i) { w.set_rail_current(i); w.invoke_show_rail(i); if w.get_page() == Page::Live && a.settings().on("railOpenOnFocus") { a.live.open(a, i); } }
        return true;
    }
    let live = w.get_page() == Page::Live;
    match g {
        Go::Enter | Go::Right | Go::Other(' ') => { if live { a.live.open(a, at) } else { a.vod.pick(a, at) } w.set_zone(Zone::Main); }
        Go::Menu => if live { a.live.rail_menu(a, at, (120.0, 140.0)) } else { a.vod.rail_menu(a, at, (120.0, 140.0)) },
        Go::Back => w.set_zone(Zone::Main),
        _ => return false,
    }
    true
}

fn main(a: &Rc<App>, g: Go, c: char) -> bool {
    let w = a.win();
    match w.get_page() {
        Page::Live => {
            let at = w.get_guide_current();
            let last = a.live.channels.borrow().len() as i32 - 1;
            if last > 0 && a.settings().on("wrapChannelList") && (g == Go::Up && at == 0 || g == Go::Down && at == last) { a.live.select(a, if at == 0 { last } else { 0 }); return true; }
            if g == Go::Up && at == 0 { to_top(a); return true; }
            if let Some(i) = moved(g, at, a.live.channels.borrow().len() as i32, w.invoke_guide_page()) { a.live.select(a, i); return true; }
            match g {
                Go::Left => if !a.live.step(a, -1) { w.set_zone(Zone::Rail); w.invoke_show_rail(w.get_rail_current()); },
                Go::Right => { a.live.step(a, 1); }
                Go::Enter | Go::Other(' ') => a.live.enter(a, at, a.live.focus()),
                Go::Menu => a.live.channel_menu(a, at, a.live.focus(), (w.get_preview_x() + 40.0, w.get_preview_y() + w.get_preview_h())),
                Go::Back => {
                    let (s, on) = (a.settings(), a.play.is_live());
                    if a.live.focus().is_some() { a.live.set_focus(a, None) } else if on && s.on("backToFullScreen") { a.play.enlarge(a) } else if on && s.on("backToCategories") { w.set_zone(Zone::Rail); w.invoke_show_rail(w.get_rail_current()) } else { to_top(a) }
                }
                _ if c == '/' => a.go(Page::Search),
                _ => return false,
            }
            true
        }
        Page::Movies | Page::Series => if w.get_details() { a.vod.page_key(a, g) } else { a.vod.key(a, g, c) },
        Page::Sports => a.sports.key(a, g, c),
        Page::Search => {
            let at = w.get_results_current();
            if g == Go::Back || g == Go::Up && at <= a.search.form.first() { w.set_results_current(-1); if g == Go::Back && at < 0 { a.go(Page::Live); } else if at < 0 { to_top(a) } else { w.invoke_type_search(); } return true; }
            if let Go::Other(_) = g && c != ' ' && c != '\0' { w.invoke_type_search(); return true; }
            form(&a.search.form, at, g, |i, by| a.search.form.act(a, i, by), |i, _| { w.set_results_current(i); w.invoke_show_result(i); })
        }
        Page::Settings => {
            let at = w.get_settings_current();
            if g == Go::Back || g == Go::Left { if !a.pages.back(a) { w.set_zone(Zone::Rail); } return true; }
            // As in 1.5: only Enter changes something.
            if g == Go::Right { return true; }
            let went = form(&a.pages.form, at, g, |i, by| a.pages.form.act(a, i, by), |i, _| { w.set_settings_current(i); w.invoke_show_setting(i); });
            if !went && g == Go::Up { to_top(a); }
            true
        }
    }
}

impl App {
    fn dialog_key(self: &Rc<Self>, g: Go) {
        let w = self.win();
        match g {
            Go::Up => self.dialog_move(-1),
            Go::Down => self.dialog_move(1),
            Go::PageUp | Go::PageDown => for _ in 0..8 { self.dialog_move(if g == Go::PageUp { -1 } else { 1 }) },
            Go::Home | Go::End => for _ in 0..self.dialog_len() { self.dialog_move(if g == Go::Home { -1 } else { 1 }) },
            Go::Enter | Go::Other(' ') => self.dialog_act(w.get_dialog_current(), 0),
            Go::Left => self.dialog_act(w.get_dialog_current(), -1),
            Go::Right => self.dialog_act(w.get_dialog_current(), 1),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{field, header, info, switch, text};
    use std::cell::RefCell;

    #[test] fn lists_stop_at_their_ends() {
        assert_eq!((moved(Go::Up, 0, 5, 3), moved(Go::PageDown, 3, 5, 3), moved(Go::End, 0, 5, 3), moved(Go::Down, 0, 0, 3), moved(Go::Enter, 1, 5, 3)), (Some(0), Some(4), Some(4), Some(0), None));
    }
    #[test] fn a_form_is_used_without_a_mouse() {
        let f = Form::default();
        let t = text("");
        f.show(vec![header("H"), switch("A", "", false, |_, _| ()), info("i"), field("B", "", false, &t)]);
        let said = RefCell::new(vec![]);
        let press = |at, g| form(&f, at, g, |i, by| said.borrow_mut().push(format!("act {i} {by}")), |i, typing| said.borrow_mut().push(format!("at {i} {typing}")));
        assert!(press(1, Go::Down) && press(3, Go::Enter) && press(1, Go::Enter) && press(1, Go::Right) && press(3, Go::Home) && press(1, Go::PageDown));
        assert!(!press(1, Go::Up), "up from the first row leaves the form");
        assert_eq!(*said.borrow(), ["at 3 true", "at 3 true", "act 1 0", "act 1 1", "at 1 false", "at 3 true"]);
    }
    #[test] fn keys_have_names() {
        let k = |k: Key| go_of(&char::from(k).to_string(), false);
        assert_eq!((k(Key::UpArrow), k(Key::Escape), k(Key::Return), go_of("x", false), go_of("", false)), (Some(Go::Up), Some(Go::Back), Some(Go::Enter), Some(Go::Other('x')), None));
        assert_eq!((go_of(&char::from(Key::F10).to_string(), true), k(Key::Menu)), (Some(Go::Menu), Some(Go::Menu)));
    }
}
