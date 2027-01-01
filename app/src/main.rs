#![cfg_attr(windows, windows_subsystem = "windows")]
mod awake;
mod engine;
mod feed;
mod guide;
mod home;
mod images;
mod keys;
mod live;
mod look;
mod more;
mod multi;
mod outside;
mod page;
mod play;
mod record;
mod script;
mod search;
mod selftest;
mod servers;
mod settings;
mod shortcuts;
mod sports;
mod system;
mod tr;
mod ui;
mod vod;

use engine::Engine;
use imd_core::secrets::Secrets;
use imd_player::{Player, attach, layout::video_rect};
use slint::{ComponentHandle, Timer, TimerMode};
use std::{path::PathBuf, process::ExitCode, rc::Rc, sync::{Arc, atomic::{AtomicBool, Ordering}}, time::Duration};
use ui::{App, app, post, set_app};

slint::include_modules!();

const NO_OPENGL: &str = "IMD TV needs OpenGL, and this computer's graphics driver doesn't offer it.";

/// The value after `name` on the command line.
pub fn arg(name: &str) -> Option<String> { std::env::args().skip_while(|a| a != name).nth(1) }

fn home(var: &str, or: &str) -> PathBuf { std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or(".".into())).join(or)) }
/// Where playlists and settings are kept; `--data` for tests.
pub fn data_dir() -> PathBuf {
    if selftest::on() { return selftest::folder(); }
    if let Some(d) = arg("--data") { return d.into(); }
    #[cfg(windows)] return home("APPDATA", "AppData/Roaming").join("IMD TV");
    #[cfg(target_os = "macos")] return home("IMDTV_DATA", "Library/Application Support").join("IMD TV");
    #[cfg(not(any(windows, target_os = "macos")))] home("XDG_DATA_HOME", ".local/share").join("imd-tv")
}
pub fn cache_dir() -> PathBuf {
    if selftest::on() { return selftest::folder().join("cache"); }
    if let Some(d) = arg("--data") { return PathBuf::from(d).join("cache"); }
    #[cfg(windows)] return home("LOCALAPPDATA", "AppData/Local").join("IMD TV").join("cache");
    #[cfg(target_os = "macos")] return home("IMDTV_CACHE", "Library/Caches").join("IMD TV");
    #[cfg(not(any(windows, target_os = "macos")))] home("XDG_CACHE_HOME", ".cache").join("imd-tv")
}

/// Kept short and beside the settings: the last run's and this one's.
struct Log(std::sync::Mutex<std::fs::File>);
impl log::Log for Log {
    fn enabled(&self, m: &log::Metadata) -> bool { m.level() <= if m.target().starts_with("imd") { log::Level::Info } else { log::Level::Warn } }
    fn log(&self, r: &log::Record) { if self.enabled(r.metadata()) { use std::io::Write; let _ = writeln!(self.0.lock().unwrap_or_else(|e| e.into_inner()), "{} {} {}: {}", chrono::Local::now().format("%d %b %H:%M:%S"), r.level(), r.target(), r.args()); } }
    fn flush(&self) {}
}

fn connect(w: &MainWindow) {
    macro_rules! on { ($set:ident, |$a:ident $(, $x:ident)*| $do:expr) => { w.$set(move |$($x),*| { if let Some($a) = app() { let $a = &$a; $a.touched.set(std::time::Instant::now()); $do; } }) }; }
    w.on_key(|t, ctrl, shift| app().is_some_and(|a| keys::key(&a, &t, ctrl, shift)));
    on!(on_go, |a, p| a.go(p));
    on!(on_rail_chosen, |a, i| { if if a.win().get_page() == Page::Live { a.live.fold(a, i) } else { a.vod.fold(a, i) } { return a.win().set_zone(Zone::Rail); } if a.win().get_page() == Page::Live { a.live.open(a, i) } else { a.vod.pick(a, i) } a.win().set_zone(Zone::Main); });
    on!(on_categories, |a| { let w = a.win(); if w.get_zone() != Zone::Rail { keys::categories(a) } else if w.global::<Theme>().get_look() == Look::Q { keys::to_top(a) } else { w.set_zone(Zone::Main) } });
    on!(on_rail_menu, |a, i, x, y| if a.win().get_page() == Page::Live { a.live.rail_menu(a, i, (x, y)) } else { a.vod.rail_menu(a, i, (x, y)) });
    on!(on_guide_play, |a, i, twice| { a.win().set_zone(Zone::Main); a.live.select(a, i); a.live.set_focus(a, None); if !twice { a.live.enter(a, i, None) } else if let Some(c) = a.live.at(i) { a.play.live(a, c, true) } });
    on!(on_guide_open, |a, i, t| { a.win().set_zone(Zone::Main); a.live.select(a, i); a.live.enter(a, i, Some(t as i64)) });
    on!(on_guide_menu, |a, i, t, x, y| a.live.channel_menu(a, i, (t >= 0).then_some(t as i64), (x, y)));
    on!(on_guide_time, |a, by| a.live.slide(a, by as i64));
    on!(on_preview_clicked, |a| a.play.enlarge(a));
    on!(on_poster_open, |a, r, c| a.vod.enter(a, r, c));
    on!(on_poster_menu, |a, r, c, x, y| a.vod.poster_menu(a, r, c, (x, y)));
    on!(on_poster_pointed, |a, r, c| a.vod.pointed(a, r, c));
    on!(on_posters_sized, |a| a.vod.sized(a));
    on!(on_vod_searched, |a| a.vod.searched(a));
    on!(on_vod_leave, |a, by| a.vod.leave_search(a, by));
    on!(on_details_pressed, |a, i| a.vod.press(a, i));
    on!(on_more_open, |a, c| a.vod.more_open(a, c));
    on!(on_more_menu, |a, c, x, y| a.vod.more_menu(a, c, (x, y)));
    on!(on_season_chosen, |a, i| a.vod.pick_season(a, i));
    on!(on_episode_open, |a, r, c| a.vod.episode(a, r, c));
    on!(on_episode_menu, |a, r, c, x, y| a.vod.episode_menu(a, r, c, (x, y)));
    on!(on_person_open, |a, i| a.vod.person_open(a, i));
    on!(on_over_open, |a, i| a.vod.over_open(a, i));
    on!(on_over_menu, |a, i, x, y| a.vod.over_menu(a, i, (x, y)));
    on!(on_details_back, |a| a.vod.close(a));
    on!(on_sports_open_part, |a, i| a.sports.open_part(a, i));
    on!(on_sports_open_day, |a, i| a.sports.open_day(a, i));
    on!(on_sports_open_hero, |a| a.sports.open_hero(a));
    on!(on_sports_hero_step, |a, by| a.sports.hero_step(a, by));
    on!(on_sports_hero_pointed, |a| a.sports.point(a, 2, 0));
    on!(on_sports_hero_menu, |a, x, y| a.sports.hero_menu(a, (x, y)));
    on!(on_sports_add_pane, |a| a.sports.add_pane(a));
    on!(on_sports_open_pane, |a| a.sports.open_pane(a));
    on!(on_sports_pane_pointed, |a| a.sports.point(a, 2, 1));
    on!(on_sports_open_game, |a, r, c| a.sports.click_game(a, r, c));
    on!(on_sports_game_pointed, |a, r, c| a.sports.point(a, r + 3, c));
    on!(on_sports_game_menu, |a, r, c, x, y| a.sports.game_menu(a, r, c, (x, y)));
    on!(on_sports_slide, |a, r, by| a.sports.slide(a, r, by));
    on!(on_sports_pick_league, |a, i| a.sports.pick_league(a, i));
    on!(on_sports_drop_team, |a, i| a.sports.drop_team(a, i));
    on!(on_sports_pick_team, |a, r, c| a.sports.pick_team(a, r, c));
    on!(on_sports_pick_comp, |a, r, c| a.sports.pick_comp(a, r, c));
    on!(on_sports_pick_table, |a| a.sports.pick_table(a));
    on!(on_sports_setting, |a, i, by| { a.sports.spot(a, 1, 0); a.sports.form.act(a, i, by) });
    on!(on_sports_sized, |a| a.sports.redraw(a));
    on!(on_game_chip, |a, r, c| a.sports.open_chip(a, r, c));
    on!(on_game_back, |a| a.sports.close_game(a));
    on!(on_searched, |a, t| a.search.typed(a, &t));
    on!(on_search_leave, |a, by| a.search.leave(a, by));
    on!(on_hit_open, |a, r, c| a.search.open(a, r, c));
    on!(on_hit_menu, |a, r, c, x, y| a.search.menu(a, r, c, (x, y)));
    on!(on_home_open, |a, r, c| a.home.enter(a, r, c));
    on!(on_home_menu, |a, r, c, x, y| a.home.menu(a, r, c, (x, y)));
    on!(on_recording_press, |a, i, x, y| a.rec.press(a, i, (x, y)));
    on!(on_recording_menu, |a, i, x, y| a.rec.menu(a, i, (x, y)));
    on!(on_section_chosen, |a, i| { a.win().set_zone(Zone::Main); a.pages.pick(a, i) });
    on!(on_setting_chosen, |a, i, by| { a.win().set_zone(Zone::Main); a.pages.form.act(a, i, by) });
    on!(on_section_up_to, |a, i| { a.win().set_zone(Zone::Main); a.pages.up_to(a, i) });
    on!(on_vod_back, |a| { a.win().invoke_take_keys(); a.vod.key(a, keys::Go::Back, ' '); });
    on!(on_section_back, |a| { a.pages.back(a); });
    on!(on_dialog_chosen, |a, i, by| a.dialog_act(i, by));
    on!(on_dialog_edited, |a, i, t| a.dialog_edit(i, &t));
    on!(on_dialog_accepted, |a| a.dialog_enter());
    on!(on_dialog_closed, |a| a.cancel_dialog());
    // Out of a text field with the arrows or Esc.
    on!(on_dialog_leave, |a, by| {
        let w = a.win();
        if w.get_dialog() { if by == 0 { a.cancel_dialog() } else { a.dialog_move(by) } }
    });
    on!(on_menu_chosen, |a, i| a.menu_act(i));
    on!(on_menu_closed, |a| a.close_menu());
    on!(on_woke, |a| a.play.wake(a));
    on!(on_video_clicked, |a| a.play.clicked(a));
    on!(on_back, |a| a.play.full(a, false));
    on!(on_pause, |a| a.play.pause(a));
    on!(on_seek, |a, v| a.play.seek(a, v));
    on!(on_volume, |a, v| { a.play.wake(a); a.play.set_volume(a, (v * 100.0).round() as i64) });
    on!(on_osd_pressed, |a, id, x, y| { a.play.wake(a); a.play.press(a, id, (x, y)) });
    on!(on_osd_open, |a, to| a.play.osd_open(a, to));
    on!(on_osd_card, |a, i| a.play.card(a, i));
    on!(on_osd_card_menu, |a, i, x, y| a.play.card_menu(a, i, (x, y)));
    on!(on_osd_pick, |a, i| a.play.up_pick(a, i));
    on!(on_play_next, |a| { a.play.play_next(a); });
    on!(on_full_wanted, |a, on| a.play.full(a, on));
    on!(on_wheel, |a, by| a.play.louder(a, by as i64 * 5));
    on!(on_player_menu, |a, x, y| a.play.menu(a, (x, y)));
    on!(on_cross_to, |a, p| keys::cross_to(a, p));
    on!(on_cross_open, |a, i| keys::cross_open(a, i));
    on!(on_cross_step, |a, by| { keys::key(a, &char::from(if by < 0 { slint::platform::Key::UpArrow } else { slint::platform::Key::DownArrow }).to_string(), false, false); });
    on!(on_multi_pressed, |a, i, x, y| a.multi.click(a, i, (x, y)));
    on!(on_multi_menu, |a, i, x, y| a.multi.menu(a, i, Some((x, y))));
    on!(on_multi_leave, |a| a.multi.ask_leave(a));
    on!(on_multi_chosen, |a, i| a.multi.choose(a, i));
    on!(on_multi_turned, |a, by| a.multi.turn(a, by));
    on!(on_multi_closed, |a| a.multi.close_panel(a));
    on!(on_tick, |a| a.seconds());
    on!(on_text_pressed, |a, i| match i { 0 => keys::categories(a), 1 => a.live.enter(a, a.win().get_guide_current(), a.live.focus()), 2 => a.live.channel_menu(a, a.win().get_guide_current(), a.live.focus(), (200.0, 200.0)), _ => keys::to_top(a) });
    on!(on_resized, |a| { a.live.sized(a); a.multi.draw(a); page(&a.win()); });
}

fn page(w: &MainWindow) {
    let s = w.window().size().to_logical(w.window().scale_factor());
    let (size, now) = ((s.width, s.height), app().map(|a| a.settings()).unwrap_or_default());
    let (l, mut c) = (look::look(&now), look::colours(&now));
    if l == Look::Retro && w.get_page() == Page::Sports { c.bg = c.dark_page(); }
    let tabs = look::tabs(&now);
    let at = tabs.iter().position(|t| t.1 == w.get_page()).unwrap_or(0);
    w.set_blades_left(at as i32);
    w.set_blades_right((tabs.len() - 1).saturating_sub(at) as i32);
    let ground = page::Ground { look: l, bg: &c.bg, dark: now.on("themeDark"), sports: w.get_page() == Page::Sports, u: w.get_u(), blades: w.get_bladed().then(|| (w.get_blades_left() as usize, w.get_blades_right() as usize)) };
    w.set_page_picture(slint::Image::from_rgba8_premultiplied(page::pixels(size, &ground, w.get_hole().then(|| {
        let at = (w.get_preview_x(), w.get_preview_y(), w.get_preview_w(), w.get_preview_h());
        if w.get_filmed() { page::Hole::film(at.0, at.2, at.3) } else if w.get_page() == Page::Sports { page::Hole::boxed(at, !w.get_sports_pane().framed) } else if w.get_framed() { page::Hole::framed(at, 16.0 * w.get_u()) } else { let h = w.get_fade_h(); page::Hole::corner(s.width - h * 16.0 / 9.0, h * 16.0 / 9.0, h) }
    }))));
    let t = w.global::<Theme>();
    t.set_win_w(s.width);
    t.set_win_h(s.height);
    if l == Look::Liquid { w.global::<Theme>().set_soft(slint::Image::from_rgba8_premultiplied(page::soft(size, &ground))); }
}

/// The wheel as a mouse turns it, in the window's own units.
fn roll(w: &slint::Window, at: slint::LogicalPosition, delta_x: f32, delta_y: f32) {
    use i_slint_core::{input::{BackendMouseEvent, TouchPhase}, lengths::LogicalPoint};
    if let Some(a) = app() { a.vod.mouse.set(at); a.vod.rolled(); }
    w.dispatch_event(slint::platform::WindowEvent::internal(BackendMouseEvent::Wheel { position: LogicalPoint::new(at.x, at.y), delta_x, delta_y, phase: TouchPhase::Moved }));
}
/// A wheel's step is 60 px, under a seventh of a row of posters in a big window: on their pages it is half a row.
fn wheel(w: &MainWindow) {
    use slint::{LogicalPosition, winit_030::{EventResult, WinitWindowAccessor, winit::event::{MouseScrollDelta, WindowEvent}}};
    w.window().on_winit_window_event(move |win, e| {
        let Some(a) = app() else { return EventResult::Propagate };
        if matches!(e, WindowEvent::MouseWheel { .. }) { a.vod.rolled(); }
        match e {
            WindowEvent::CursorMoved { position: p, .. } => { let p = p.to_logical::<f32>(win.scale_factor() as f64); a.vod.mouse.set(LogicalPosition::new(p.x, p.y)); }
            WindowEvent::MouseWheel { delta: MouseScrollDelta::LineDelta(x, y), .. } => { let w = a.win(); if matches!(w.get_page(), Page::Movies | Page::Series) && w.get_zone() == Zone::Main && !w.get_dialog() && !w.get_menu() && !w.get_full() {
                let step = 110.0 * w.get_u();
                roll(win, a.vod.mouse.get(), x * step, y * step);
                return EventResult::PreventDefault;
            } }
            _ => {}
        }
        EventResult::Propagate
    });
}

/// macOS can bring a window back from full screen in the size it was first opened with: this puts it back where it was.
fn come_back(w: &MainWindow) -> Timer {
    let (w, t) = (w.as_weak(), Timer::default());
    let (mut before, mut big, mut left) = (None, None, 0);
    t.start(TimerMode::Repeated, Duration::from_millis(300), move || {
        let Some(w) = w.upgrade() else { return };
        let (w, now) = (w.window(), (w.window().position(), w.window().size()));
        if w.is_fullscreen() { (big, left) = (Some(now.1), 20); return; }
        if left == 0 { before = Some(now); return; }
        // It keeps the size of the screen until it has shrunk.
        left -= 1;
        if big == Some(now.1) { return; }
        left = 0;
        if let Some((at, size)) = before && size != now.1 && !w.is_maximized() { w.set_size(size); w.set_position(at); }
    });
    t
}

fn run() -> Result<ExitCode, String> {
    let dir = data_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{} can't be used: {e}", dir.display()))?;
    // Two at once would update the same playlists twice and use two of the provider's connections.
    let alone = std::fs::File::create(dir.join("running")).map_err(|e| e.to_string())?;
    if alone.try_lock().is_err() { return Err("IMD TV is already open.".into()); }
    let _ = std::fs::rename(dir.join("log.txt"), dir.join("log-before.txt"));
    if let Ok(f) = std::fs::File::create(dir.join("log.txt")) { let _ = log::set_boxed_logger(Box::new(Log(f.into()))).map(|()| log::set_max_level(log::LevelFilter::Info)); }

    let no_opengl = |e: String| format!("{NO_OPENGL}\n({e})");
    slint::BackendSelector::new().require_opengl().select().map_err(|e| no_opengl(e.to_string()))?;
    // The name the desktop finds the icon by.
    let _ = slint::set_xdg_app_id("imd-tv");
    let w = MainWindow::new().map_err(|e| no_opengl(e.to_string()))?;
    let secrets = if selftest::on() || std::env::args().any(|a| a == "--session-secrets") { Secrets::session() }
        // Tests that close the app and open it again, without touching the person's key store.
        else if arg("--script").is_some() && std::env::args().any(|a| a == "--test-secrets") { Secrets::with_key(&[7; 32]) } else { Secrets::system() };
    let e = Arc::new(Engine::open(&dir, &cache_dir(), secrets).map_err(|e| e.to_string())?);
    e.has_recordings(imd_core::record::Recordings::new(e.db.clone(), e.http.clone(), record::Host { e: Arc::downgrade(&e) }));
    if selftest::on() { selftest::prepare(&e, &dir).map_err(|e| e.to_string())?; }
    // The player tells of every step; the screen hears once for a burst.
    static TOLD: AtomicBool = AtomicBool::new(false);
    let player = Player::new(|| if !TOLD.swap(true, Ordering::AcqRel) { post(|a| { TOLD.store(false, Ordering::Release); a.play.changed(a); }); })?;
    let images = images::Images::new(e.http.clone(), { let e = e.clone(); Arc::new(move |u: &str| e.signed(u)) }, cache_dir().join("images"), || if let Some(a) = app() { a.arrived(); });
    connect(&w);
    let a = App::new(&w, e.clone(), player.clone(), images);
    set_app(Some(a.clone()));

    let broken = Rc::new(std::cell::RefCell::new(None));
    let b = broken.clone();
    let main = player.clone();
    attach(&w, move |at| if at == 0 { Some(main.clone()) } else { app()?.multi.player(at - 1) }, |w, at| {
        if at > 0 { let (a, s) = (app()?, w.window().size()); return Some((video_rect((s.width, s.height), Some(a.multi.place(&a, at - 1)?), w.window().scale_factor())?, true)); }
        if !w.get_video() { return None; }
        let s = w.window().size();
        let hole = if w.get_full() { None } else if w.get_preview() { Some((w.get_preview_x(), w.get_preview_y(), w.get_preview_w(), w.get_preview_h())) } else { return None };
        Some((video_rect((s.width, s.height), hole, w.window().scale_factor())?, !w.get_full() && w.get_inset()))
    }, |w, at, p| if at == 0 { w.set_video_picture(p) } else if let Some(a) = app() { a.multi.picture(at - 1, p) }, move |e| { *b.borrow_mut() = Some(e); let _ = slint::quit_event_loop(); }).map_err(no_opengl)?;

    let (width, height) = (e.number("window-w", 1280.0) as f32, e.number("window-h", 760.0) as f32);
    w.window().set_size(slint::LogicalSize::new(width.clamp(640.0, 7680.0), height.clamp(420.0, 4320.0)));
    w.global::<Say>().on_of(|_, t| tr::tr(&t).into());
    a.speak();
    page(&w);
    a.live.begin(&a);
    a.vod.begin(&a);
    wheel(&w);
    a.sports.begin(&a);
    a.pages.begin(&a);
    a.play.begin(&a);
    a.home.begin(&a);
    a.multi.begin(&a);
    // Left by a run that was cut short.
    let _ = std::fs::remove_dir_all(feed::folder(&a.settings()));
    a.rec.begin(&a);
    settings::serve(&a);
    w.window().on_close_requested(|| if app().is_none_or(|a| a.rec.may_close(&a)) { slint::CloseRequestResponse::HideWindow } else { slint::CloseRequestResponse::KeepWindowShown });
    a.minute();
    a.data_changed();
    let first = a.active.get().is_none();
    if first { a.go(Page::Settings); a.pages.show(&a, "Playlists & Servers/Playlists"); settings::form(&a, None); } else if a.base() == Page::Home { a.go(Page::Home); } else if a.look() == Look::Game && !a.settings().last_channel_on_start { keys::cross(&a); }
    if e.damaged { settings::damaged(&a); } else { system::begin(&a, first); }
    if !first && a.settings().last_channel_on_start {
        a.job(|e| { let id = e.number("channel", 0.0) as i64; imd_core::lists::by_ids(&e.db, e.providers.active()?.unwrap_or(0), &[id], &e.settings()) }, |a, r| if let Some(c) = r.ok().and_then(|l| l.into_iter().next()) && !a.play.anything() { a.play.live(a, c, false) });
    }
    if !selftest::on() && !std::env::args().any(|a| a == "--no-updates") { a.update(false, true); }

    let (tick, minute, due) = (Timer::default(), Timer::default(), Timer::default());
    tick.start(TimerMode::Repeated, Duration::from_millis(500), || if let Some(a) = app() { a.play.tick(&a); a.multi.tick(&a); a.rec.tick(&a); });
    let mut last = 0;
    minute.start(TimerMode::Repeated, Duration::from_secs(1), move || { let m = imd_core::now_ms() / 60_000; if m != last { last = m; if let Some(a) = app() { a.minute(); } } if let Some(a) = app() { a.sports.tick(&a); a.rec.remind(&a); a.measure(); } });
    due.start(TimerMode::Repeated, Duration::from_secs(600), || if let Some(a) = app() { a.update(false, false) });
    drop(a);
    let _back = cfg!(target_os = "macos").then(|| come_back(&w));
    let failed = Rc::new(std::cell::Cell::new(false));
    let _script = if selftest::on() { Some(script::play(&w, selftest::SCRIPT, failed.clone())) } else { arg("--script").map(|f| script::run(&w, &f, failed.clone())) };

    w.run().map_err(|e| no_opengl(e.to_string()))?;

    if let Some(a) = app() {
        let s = w.window().size().to_logical(w.window().scale_factor());
        if !w.get_full() && !w.get_multi_full() && !w.window().is_maximized() { e.keep("window-w", s.width); e.keep("window-h", s.height); }
        a.multi.quit();
        a.play.quit(&a);
        e.rec().quit();
    }
    set_app(None);
    // The box has what was watched here when someone carries on there; it isn't waited for long.
    if imd_core::follow::client::follow_state(&e.db).ok().flatten().is_some() {
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || { let _ = imd_core::follow::client::send_history(&e.db, &e.http); let _ = done.send(()); });
        let _ = wait.recv_timeout(Duration::from_secs(4));
    }
    drop(alone);
    if selftest::on() { selftest::finish(!failed.get() && broken.borrow().is_none(), script::told(), &dir); }
    match broken.take() { Some(e) => Err(no_opengl(e)), None => Ok(ExitCode::from(failed.get() as u8)) }
}

impl App {
    /// More pictures are here: what waits for one is drawn again.
    fn arrived(self: &Rc<Self>) {
        thread_local! { static SOON: Timer = Timer::default(); }
        // Many come at once while scrolling.
        SOON.with(|t| if !t.running() { t.start(TimerMode::SingleShot, Duration::from_millis(60), || if let Some(a) = app() {
            a.dialog_arrived();
            if a.win().get_page() == Page::Live && !a.win().get_cross() { a.live.redraw(); a.live.hero(&a); } else if a.win().get_page() == Page::Home { a.home.draw(&a); } else if a.win().get_page() == Page::Sports { a.sports.redraw(&a); } else if a.win().get_page() == Page::Recordings { a.rec.draw(&a); } else if a.win().get_page() == Page::Search { a.search.arrived(&a); } else { a.vod.arrived(&a); }
        }) });
    }
}

/// glibc gives every one of mpv's threads its own store of memory and keeps what each has held: 449 MB after 80 channels, against 237 MB with two.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn share_memory() {
    unsafe extern "C" { fn mallopt(param: i32, value: i32) -> i32; }
    const M_ARENA_MAX: i32 = -8;
    // SAFETY: called first in main, before any other thread exists.
    unsafe { mallopt(M_ARENA_MAX, 2) };
}

fn main() -> ExitCode {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    share_memory();
    match run() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            log::error!("{e}");
            let _ = rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("IMD TV").set_description(&e).show();
            ExitCode::from(2)
        }
    }
}
