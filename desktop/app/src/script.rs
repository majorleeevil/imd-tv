//! `--script FILE`: uses the app as a person would, for tests. One step a line: `key Down`, `type text`, `click X Y`, `right X Y`,
//! `wheel X Y N`, `size W H`, `wait MS`, `shot FILE`, `say` (prints where the app is), `expect WORD` (fails unless `say` has it),
//! `picture` (fails unless the video moves), `moves X Y W H` (fails unless that part of the window changes), `quit`.
use crate::MainWindow;
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model, SharedString, Timer, TimerMode, platform::{Key, PointerEventButton, WindowEvent}};
use std::{cell::Cell, collections::VecDeque, rc::Rc, time::{Duration, Instant}};

fn key(name: &str) -> SharedString {
    let k = match name { "Up" => Key::UpArrow, "Down" => Key::DownArrow, "Left" => Key::LeftArrow, "Right" => Key::RightArrow, "PageUp" => Key::PageUp, "PageDown" => Key::PageDown, "Home" => Key::Home, "End" => Key::End,
        "Enter" => Key::Return, "Esc" => Key::Escape, "Tab" => Key::Tab, "Menu" => Key::Menu, "F11" => Key::F11, "Backspace" => Key::Backspace, "Space" => return " ".into(), other => return other.into() };
    char::from(k).into()
}
fn send(w: &MainWindow, name: &str) {
    let (ctrl, name) = name.strip_prefix("Ctrl+").map_or((false, name), |n| (true, n));
    let c = SharedString::from(char::from(Key::Control));
    if ctrl { w.window().dispatch_event(WindowEvent::KeyPressed { text: c.clone() }); }
    let text = key(name);
    w.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    w.window().dispatch_event(WindowEvent::KeyReleased { text });
    if ctrl { w.window().dispatch_event(WindowEvent::KeyReleased { text: c }); }
}
/// Everything a step can look for, on one line.
fn state(w: &MainWindow) -> String {
    let rows = |m: slint::ModelRc<crate::FormRow>| m.iter().map(|r| format!("{}{}{}", r.title, if r.value.is_empty() { String::new() } else { format!("={}", r.value) }, if r.off { "[off]" } else if r.on { "[on]" } else { "" })).collect::<Vec<_>>().join("|");
    let g = w.get_guide_rows();
    let row = g.row_data(w.get_guide_current() as usize);
    let n = w.get_now();
    let mut s = format!("page={:?} zone={:?} full={} over={} video={} rail={}/{} guide={}/{} at={} focus={} day={} hero=[{} / {} / {}] playing={} now=[{} / {} / {} {}-{} seek={} paused={} opening={}] toast=[{}] busy=[{}] number=[{}]",
        w.get_page(), w.get_zone(), w.get_full(), w.get_guide_over(), w.get_video(), w.get_rail_current(), w.get_rail_rows().row_count(), w.get_guide_current(), g.row_count(), row.map_or(String::new(), |r| r.name.into()), w.get_guide_focus(), w.get_guide_day(),
        w.get_hero_channel(), w.get_hero_title(), w.get_hero_badges().iter().map(|b| b.to_string()).collect::<Vec<_>>().join(" "), w.get_guide_playing(), 
        n.title, n.line, n.stream, n.at, n.length, n.can_seek, n.paused, n.opening, w.get_toast(), w.get_busy(), w.get_number());
    if w.get_hint() != "" { s += &format!(" hint=[{}] carried={}", w.get_hint(), w.get_guide_carried()); }
    if w.get_zone() == crate::Zone::Rail || w.get_rail_rows().iter().any(|r| r.header) { s += &format!(" list=[{}]", w.get_rail_rows().iter().map(|r| format!("{}{}", r.text, r.fold)).collect::<Vec<_>>().join("|")); }
    if w.get_cross() { s += &format!(" cross={:?}/{}", w.get_cross_page(), w.get_cross_item()); }
    if w.get_full() {
        let names = |m: slint::ModelRc<crate::OsdButton>| m.iter().map(|b| b.name.to_string()).collect::<Vec<_>>().join("|");
        if n.kept { s += &format!(" kept={:.2} behind=[{}] badge=[{}]", n.kept_part, n.behind, n.badge); }
        s += &format!(" osd={:?}/{} controls={} banner={} buttons=[{}] tools=[{}] cards=[{}] up={} skipped=[{}] trouble=[{}] stats=[{}] offer={} part=[{}] info=[{}] badges=[{}]", w.get_osd(), w.get_osd_at(), w.get_controls(), w.get_banner(), names(w.get_osd_buttons()), names(w.get_osd_tools()),
            w.get_osd_cards().iter().map(|c| format!("{}: {}", c.title, c.line)).collect::<Vec<_>>().join("|"), w.get_osd_up().row_count(), n.skipped, n.trouble, n.stats.replace('\n', " / "), n.next_shade >= 0.0, n.skip_part, n.info, w.get_osd_badges().iter().map(|b| b.to_string()).collect::<Vec<_>>().join(" "));
    }
    if w.get_page() == crate::Page::Live { s += &format!(" top={}", w.get_top_seen()); }
    if matches!(w.get_page(), crate::Page::Movies | crate::Page::Series) && let Some(a) = crate::ui::app() { s += &a.vod.state(&a); }
    if w.get_page() == crate::Page::Sports && let Some(a) = crate::ui::app() { s += &a.sports.state(&a); }
    if w.get_multi() && let Some(a) = crate::ui::app() { s += &a.multi.state(&a); }
    if w.get_menu() { s += &format!(" menu=[{}: {}]", w.get_menu_title(), w.get_menu_items().iter().map(|i| i.text.to_string()).collect::<Vec<_>>().join("|")); }
    if w.get_dialog() { s += &format!(" dialog=[{}: {}] at={} note=[{}]", w.get_dialog_title(), rows(w.get_dialog_rows()), w.get_dialog_current(), slint::Model::row_data(&w.get_dialog_rows(), w.get_dialog_current().max(0) as usize).map(|r| r.note).unwrap_or_default()); }
    if w.get_page() == crate::Page::Settings { s += &format!(" tabs=[{}]", w.get_tabs().iter().map(|t| t.name.to_string()).collect::<Vec<_>>().join("|")); s += &format!(" settings=[{}{}: {}] at={}", w.get_section_path().iter().map(|p| p.to_string()).collect::<Vec<_>>().join(" › "), "", rows(w.get_settings()), w.get_settings_current()); }
    if w.get_page() == crate::Page::Home && let Some(a) = crate::ui::app() { s += &a.home.state(&a); }
    if let Some(a) = crate::ui::app() { if a.settings().on("recordingOn") || w.get_page() == crate::Page::Live { s += &crate::record::told(&a); } if w.get_page() == crate::Page::Recordings { s += &a.rec.state(&a); } }
    if w.get_page() == crate::Page::Search { if let Some(a) = crate::ui::app() { s += &a.search.state(&a); } }
    s
}
thread_local! { static TOLD: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) }; }
/// Kept as well as printed: a Windows app has nowhere to print to.
fn tell(t: String) { println!("{t}"); TOLD.with_borrow_mut(|s| { s.push_str(&t); s.push('\n'); }); }
pub fn told() -> String { TOLD.take() }
fn moving(a: &[u8], b: &[u8]) -> bool { let varied = |l: &[u8]| l.chunks_exact(4).any(|p| p[..3] != l[..3]); varied(a) && varied(b) && a != b }

fn shot(w: &MainWindow, file: &str) {
    match w.window().take_snapshot() {
        Ok(p) => if let Err(e) = image::RgbaImage::from_raw(p.width(), p.height(), p.as_bytes().to_vec()).map_or(Ok(()), |i| image::DynamicImage::from(i).into_rgb8().save(file)) { tell(format!("no picture: {e}")); },
        Err(e) => tell(format!("no picture: {e}")),
    }
}

/// The caller keeps the timer. `failed` is set when something expected wasn't there.
pub fn run(w: &MainWindow, file: &str, failed: Rc<Cell<bool>>) -> Timer {
    let text = std::fs::read_to_string(file).unwrap_or_else(|e| { tell(format!("FAIL {file}: {e}")); failed.set(true); "quit".into() });
    play(w, &text, failed)
}
pub fn play(w: &MainWindow, text: &str, failed: Rc<Cell<bool>>) -> Timer {
    // The person's own mouse and keys stay out of it.
    use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent as Real};
    w.window().on_winit_window_event(|_, e| if matches!(e, Real::CursorMoved { .. } | Real::CursorEntered { .. } | Real::MouseInput { .. } | Real::MouseWheel { .. } | Real::KeyboardInput { .. } | Real::Touch(_)) { EventResult::PreventDefault } else { EventResult::Propagate });
    let mut steps: VecDeque<String> = text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
    let (weak, timer) = (w.as_weak(), Timer::default());
    // `expect` waits up to six seconds for what it looks for.
    let (mut until, mut trying) = (Instant::now(), None::<Instant>);
    let mut looked = false;
    let mut looks: Vec<Vec<u8>> = vec![];
    timer.start(TimerMode::Repeated, Duration::from_millis(60), move || {
        let Some(w) = weak.upgrade() else { return };
        if Instant::now() < until { return; }
        // Lost its way: what follows would only wait for things that can't come.
        if TOLD.with_borrow(|t| t.lines().filter(|l| l.starts_with("FAIL")).count()) >= 3 { steps.clear(); let _ = slint::quit_event_loop(); return; }
        let Some(step) = steps.front().cloned() else { return };
        let (what, rest) = step.split_once(' ').unwrap_or((&step, ""));
        let n: Vec<f32> = rest.split(' ').filter_map(|x| x.parse().ok()).collect();
        let at = || LogicalPosition::new(n.first().copied().unwrap_or(0.0), n.get(1).copied().unwrap_or(0.0));
        let press = |button| { let position = at(); for e in [WindowEvent::PointerMoved { position }, WindowEvent::PointerPressed { position, button }, WindowEvent::PointerReleased { position, button }] { w.window().dispatch_event(e); } };
        match what {
            "key" => for k in rest.split(' ') { send(&w, k); },
            "type" => for c in rest.chars() { send(&w, &c.to_string()); },
            "click" => press(PointerEventButton::Left),
            "right" => press(PointerEventButton::Right),
            // From one place to another with the button held.
            "drag" if n.len() == 4 => {
                let to = |i: f32| LogicalPosition::new(n[0] + (n[2] - n[0]) * i / 10.0, n[1] + (n[3] - n[1]) * i / 10.0);
                let button = PointerEventButton::Left;
                w.window().dispatch_event(WindowEvent::PointerPressed { position: to(0.0), button });
                for i in 1..=10 { w.window().dispatch_event(WindowEvent::PointerMoved { position: to(i as f32) }); }
                w.window().dispatch_event(WindowEvent::PointerReleased { position: to(10.0), button });
            }
            "move" => w.window().dispatch_event(WindowEvent::PointerMoved { position: at() }),
            "wheel" => crate::roll(w.window(), at(), 0.0, n.get(2).copied().unwrap_or(-96.0)),
            "size" => w.window().set_size(LogicalSize::new(at().x, at().y)),
            "wait" => until = Instant::now() + Duration::from_millis(rest.parse().unwrap_or(0)),
            "shot" => shot(&w, rest),
            // A settings page by its path ("Appearance/App"), once settings are open.
            "section" => { w.set_zone(crate::Zone::Main); if !crate::ui::app().is_some_and(|a| a.pages.show(&a, rest)) { tell(format!("FAIL no such page: {rest}")); failed.set(true); } }
            // As picked in Settings: "TELETEXT".
            "theme" => if let Some(a) = crate::ui::app() { a.change(|s| crate::look::set_theme(s, rest)); },
            // A reminder for the guide's channel, SECONDS from now.
            "due" => if let Some(a) = crate::ui::app() && let Some(c) = a.live.at(a.win().get_guide_current()) { crate::record::due(&a, c.id, rest.parse().unwrap_or(0)); },
            "say" => tell(state(&w)),
            // A box that wants to follow this computer: asks, or with the code on screen pairs and copies.
            "follow" => if let Some(a) = crate::ui::app() && let Some(port) = a.master.borrow().as_ref().map(|m| m.port) {
                use imd_core::follow::protocol::{self as p, Request};
                let code: String = w.get_dialog_rows().iter().map(|r| r.title.replace(' ', "")).find(|t| t.len() == 6 && t.bytes().all(|b| b.is_ascii_digit())).unwrap_or_default();
                let name = rest.to_string();
                a.job(move |e| {
                    let ask = |r: Request| -> imd_core::Result<(u16, Vec<u8>)> {
                        let h: Vec<_> = r.headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
                        let a = e.http.send(&format!("http://127.0.0.1:{port}{}", r.path.path()), &imd_core::http::Req { headers: &h, post: (r.path.method() == "POST").then_some(("application/octet-stream", &r.body[..])), ..Default::default() })?;
                        Ok((a.status(), a.bytes(64 << 20)?))
                    };
                    if code.is_empty() { return ask(p::hello(&name)).map(|a| format!("asked {}", a.0)); }
                    let Some(paired) = ask(p::pair(&name, &code)).ok().and_then(|(s, b)| p::read_pair(s, &b)) else { return Ok("not paired".into()) };
                    let (s, b) = ask(p::snapshot(&paired.follower_id, None, false))?;
                    let p::SnapshotAnswer::New { snapshot, .. } = p::read_snapshot(&paired.key, s, None, None, &b)? else { return Ok(format!("no copy: {s}")) };
                    Ok(format!("copied {} playlists, {} settings", snapshot.backup.playlists.len(), snapshot.backup.settings.len()))
                }, |_, r| tell(format!("follow: {}", r.unwrap_or_else(|e| e.to_string()))));
            },
            // The video's own pixels (in Multi-Watch those of the tile in place 1 to 4), twice: not all one colour, and not the same.
            "picture" => {
                let since = *trying.get_or_insert_with(|| { looked = false; Instant::now() });
                if std::mem::replace(&mut looked, true) { looks.push(imd_player::looked()); }
                if looks.len() < 2 { imd_player::look(rest.parse().unwrap_or(0)); w.window().request_redraw(); until = Instant::now() + Duration::from_millis(500); return; }
                let (a, b) = (looks.pop().unwrap_or_default(), looks.pop().unwrap_or_default());
                if moving(&a, &b) { tell(format!("ok   {step}")); }
                // A busy computer takes a while to the first picture.
                else if since.elapsed() < Duration::from_secs(6) { looked = false; return; } else { tell(format!("FAIL {step}: black or still")); failed.set(true); }
            }
            "moves" => {
                let part = || w.window().take_snapshot().ok().and_then(|p| image::RgbaImage::from_raw(p.width(), p.height(), p.as_bytes().to_vec())).map_or(vec![], |i| {
                    let k = w.window().scale_factor();
                    let v = |i: usize| (n.get(i).copied().unwrap_or(0.0) * k) as u32;
                    image::imageops::crop_imm(&i, v(0), v(1), v(2), v(3)).to_image().into_raw()
                });
                let since = *trying.get_or_insert_with(Instant::now);
                if looks.is_empty() { looks.push(part()); }
                let moved = looks[0] != part();
                if !moved && since.elapsed() < Duration::from_secs(6) { until = Instant::now() + Duration::from_millis(300); return; }
                looks.clear();
                if moved { tell(format!("ok   {step}")); } else { tell(format!("FAIL {step}: still")); failed.set(true); }
            }
            // The row of the menu, question or settings page that begins with TEXT.
            "pick" => {
                let (menu, dialog) = (w.get_menu(), w.get_dialog());
                let names: Vec<String> = if menu { w.get_menu_items().iter().map(|r| r.text.into()).collect() } else { (if dialog { w.get_dialog_rows() } else { w.get_settings() }).iter().map(|r| r.title.into()).collect() };
                let i = names.iter().position(|n| n == rest).or_else(|| names.iter().position(|n| n.starts_with(rest)));
                let Some(i) = i.map(|i| i as i32) else {
                    if trying.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(6) { return; }
                    tell(format!("FAIL {step}\n     {}", state(&w)));
                    return failed.set(steps.pop_front().is_some());
                };
                if menu { w.set_menu_current(i) } else if dialog { w.set_dialog_current(i) } else { w.set_settings_current(i) }
                send(&w, "Enter");
            }
            "expect" | "refuse" => {
                let s = state(&w);
                if s.contains(rest) != (what == "expect") {
                    let since = *trying.get_or_insert_with(Instant::now);
                    if since.elapsed() < Duration::from_secs(6) { return; }
                    tell(format!("FAIL {step}\n     {s}"));
                    failed.set(true);
                } else { tell(format!("ok   {step}")); }
            }
            "quit" => { let _ = slint::quit_event_loop(); }
            other => { tell(format!("FAIL no such step: {other}")); failed.set(true); }
        }
        trying = None;
        steps.pop_front();
    });
    timer
}

#[cfg(test)]
mod tests {
    #[test] fn black_or_still_is_not_a_picture() {
        let (black, one, two) = ([0u8, 0, 0, 255].repeat(3), [0, 0, 0, 255, 9, 0, 0, 255], [0, 0, 0, 255, 0, 9, 0, 255]);
        assert!(super::moving(&one, &two) && !super::moving(&one, &one) && !super::moving(&black, &one) && !super::moving(&[], &one));
    }
}
