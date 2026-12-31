//! The settings pages: playlists, categories, guide, looks, playback, parental controls, backups and the TV box.
use crate::{Page, RailRow, engine::{Typed, playlist_of}, ui::{App, Do, Form, Row, Text, button, choice, day, field, header, info, switch, text}};
use imd_core::{backup::file::Backup, db::rows::{CategoryRow, EpgSourceRow, ProviderRow}, edit, epg::status, follow::{client, discover::{self, FoundBox}}, lists, model::*, names::{countries, display_name::{category_name, parse_strip_list}}, parental::pin_hash, secrets::Login, settings::*};
use slint::{ModelRc, VecModel};
use std::{cell::{Cell, RefCell}, collections::{HashMap, HashSet}, rc::Rc, sync::Arc, time::Duration};

pub const SECTIONS: [&str; 11] = ["Playlists", "Categories", "Languages and countries", "Guide", "Live TV", "Films and series", "SportsHub", "Playback", "Parental controls", "Backup and TV box", "About"];

/// Two letters, three letters, name.
pub const LANGUAGES: &[(&str, &str, &str)] = &[("ar", "ara", "Arabic"), ("bg", "bul", "Bulgarian"), ("cs", "cze", "Czech"), ("da", "dan", "Danish"), ("nl", "dut", "Dutch"), ("en", "eng", "English"), ("et", "est", "Estonian"),
    ("fi", "fin", "Finnish"), ("fr", "fre", "French"), ("de", "ger", "German"), ("el", "gre", "Greek"), ("he", "heb", "Hebrew"), ("hi", "hin", "Hindi"), ("hr", "hrv", "Croatian"), ("hu", "hun", "Hungarian"), ("id", "ind", "Indonesian"),
    ("it", "ita", "Italian"), ("ja", "jpn", "Japanese"), ("ko", "kor", "Korean"), ("no", "nor", "Norwegian"), ("fa", "per", "Persian"), ("pl", "pol", "Polish"), ("pt", "por", "Portuguese"), ("ro", "rum", "Romanian"),
    ("ru", "rus", "Russian"), ("sk", "slo", "Slovak"), ("es", "spa", "Spanish"), ("sv", "swe", "Swedish"), ("th", "tha", "Thai"), ("tr", "tur", "Turkish")];

/// What a page needs from the database, read before it is shown.
#[derive(Default)]
struct Known { playlists: Vec<ProviderRow>, counts: HashMap<i64, i64>, categories: Vec<CategoryRow>, countries: Vec<edit::CountryCount>, sources: Vec<(String, EpgSourceRow)>, follows: Option<client::Following> }

#[derive(Default)]
pub struct Pages { section: Cell<i32>, kind: Cell<Kind>, known: RefCell<Known>, asked: Cell<u64>, pub form: Form }

impl Pages {
    pub fn begin(&self, a: &Rc<App>) { a.win().set_sections(ModelRc::from(Rc::new(VecModel::from(SECTIONS.map(|s| RailRow { text: s.into(), ..Default::default() }).to_vec())))); }
    pub fn open(&self, a: &Rc<App>) { self.pick(a, self.section.get()); }
    pub fn pick(&self, a: &Rc<App>, i: i32) {
        let i = i.clamp(0, SECTIONS.len() as i32 - 1);
        self.section.set(i);
        let w = a.win();
        w.set_section(i);
        w.set_section_title(SECTIONS[i as usize].into());
        w.set_settings(self.form.show(vec![]));
        self.load(a, true);
    }
    /// After a change: the same page, as it is now.
    pub fn refresh(&self, a: &Rc<App>) { if a.win().get_page() == Page::Settings { self.load(a, false); } }
    fn load(&self, a: &Rc<App>, new: bool) {
        let asked = self.asked.get() + 1;
        self.asked.set(asked);
        let (i, kind) = (self.section.get(), self.kind.get());
        a.job(move |e| -> imd_core::Result<Known> {
            let mut k = Known { playlists: e.providers.in_order()?, follows: client::follow_state(&e.db)?, ..Default::default() };
            let active = e.providers.active()?;
            match (i, active) {
                (0, _) => k.counts = e.db.read(|c| imd_core::db::all(c, "SELECT providerId, count(*) FROM channel GROUP BY providerId", [], |r| Ok((r.get(0)?, r.get(1)?))))?.into_iter().collect(),
                (1, Some(p)) => k.categories = lists::categories(&e.db, p, kind)?,
                (2, Some(p)) => k.countries = edit::country_counts(&e.db, p)?,
                (3, _) => for p in &k.playlists { k.sources.extend(e.db.epg_sources(p.id)?.into_iter().map(|s| (p.name.clone(), s))); },
                _ => {}
            }
            Ok(k)
        }, move |a, r| {
            let p = &a.pages;
            if p.asked.get() != asked { return; }
            match r { Ok(k) => *p.known.borrow_mut() = k, Err(e) => return a.say(e.to_string()) }
            let rows = p.rows(a);
            if new { a.win().set_settings(p.form.show(rows)); a.win().set_settings_current(p.form.first()); a.win().invoke_show_setting(0); } else { p.form.update(rows); }
        });
    }

    fn rows(&self, a: &Rc<App>) -> Vec<Row> {
        let (s, k) = (a.settings(), self.known.borrow());
        match self.section.get() {
            0 => playlists(a, &k),
            1 => self.categories(a, &k),
            2 => languages(a, &s, &k),
            3 => guide(&s, &k),
            4 => vec![
                flag("Merge duplicate channels", "The same channel in several qualities is shown once", s.merge_channels, |s, v| s.merge_channels = v),
                flag("Merge across categories", "", s.merge_across, |s, v| s.merge_across = v),
                pick("Copy to play", "Of a merged channel", &[(MergeBy::Resolution, "The best picture"), (MergeBy::Latency, "The quickest to answer")], s.merge_by, |s, v| s.merge_by = v),
                flag("Catch-up", "Watch programmes that have been on, where the playlist keeps them", s.catch_up_on, |s, v| s.catch_up_on = v),
                flag("Catch-up category", "", s.show_catch_up_category, |s, v| s.show_catch_up_category = v),
                flag("Recently watched", "", s.show_recent, |s, v| s.show_recent = v),
                flag("All channels", "One list of every category shown", s.all_channels, |s, v| s.all_channels = v),
                flag("Other playlists in the category list", "", s.rail_other_playlists, |s, v| s.rail_other_playlists = v),
                flag("Keep the category list open", "Beside the guide, where the window is wide enough", s.rail_docked, |s, v| s.rail_docked = v),
                flag("Your categories in every playlist", "", s.global_groups, |s, v| s.global_groups = v),
                flag("Favourites for each playlist", "Off: one list for all", s.favourites_per_playlist, |s, v| s.favourites_per_playlist = v),
                flag("Categories from A to Z", "", s.categories_az, |s, v| s.categories_az = v),
                flag("Category counts", "", s.show_category_counts, |s, v| s.show_category_counts = v),
                flag("Channel numbers", "", s.show_channel_numbers, |s, v| s.show_channel_numbers = v),
                flag("Number each category from 1", "", s.number_per_category, |s, v| s.number_per_category = v),
                flag("Hide heading channels", "Rows like ##### SPORT #####", s.hide_header_channels, |s, v| s.hide_header_channels = v),
                flag("Remove symbols from names", "", s.remove_name_symbols, |s, v| s.remove_name_symbols = v),
                flag("Tidy capitals in names", "", s.capitalise_names, |s, v| s.capitalise_names = v),
                header("When the app starts"),
                flag("Play the last channel", "", s.last_channel_on_start, |s, v| s.last_channel_on_start = v),
                flag("Open Favourites", "", s.start_on_favourite, |s, v| s.start_on_favourite = v),
                header("Clock"),
                flag("Show the time", "", s.show_date_time, |s, v| s.show_date_time = v),
                flag("Show the date", "", s.show_date, |s, v| s.show_date = v),
                flag("24-hour clock", "", s.clock_24h, |s, v| s.clock_24h = v),
                header("Logos, in this order"),
                logo_row(&s),
            ],
            5 => vec![
                pick("Sort by", "", &[(VodSort::Playlist, "Playlist's order"), (VodSort::Az, "A to Z"), (VodSort::Added, "Newest first")], s.vod_sort, |s, v| s.vod_sort = v),
                flag("Tidy titles", "Leaves out tags like |EN| and 4K", s.vod_tidy_titles, |s, v| s.vod_tidy_titles = v),
                flag("Recently added", "", s.vod_recently_added, |s, v| s.vod_recently_added = v),
                flag("Unwatched favourites", "", s.vod_unwatched_favs, |s, v| s.vod_unwatched_favs = v),
                flag("Continue watching first", "", s.continue_first, |s, v| s.continue_first = v),
                flag("Play the next episode by itself", "", s.autoplay_next, |s, v| s.autoplay_next = v),
            ],
            6 => sports(&s),
            7 => playback(a, &s),
            8 => parental(&s),
            9 => boxes(&s, &k),
            _ => vec![
                info(format!("IMD TV {} for Linux, Windows and macOS.", env!("CARGO_PKG_VERSION"))),
                info("Free software under the GNU General Public License, version 3 or later. It comes with no warranty."),
                info("It uses mpv and FFmpeg to play, Slint for its screens, SQLite, and logos from the tv-logo project. IMD TV gives no channels: it plays the playlists you add."),
                info(format!("Your playlists, settings and log are in {}", crate::data_dir().display())),
            ],
        }
    }
    fn categories(&self, a: &Rc<App>, k: &Known) -> Vec<Row> {
        let Some(p) = k.playlists.iter().find(|p| Some(p.id) == a.active.get()) else { return vec![info("Add a playlist first.")] };
        let kinds = [Kind::Live, Kind::Movie, Kind::Series];
        let at = kinds.iter().position(|x| *x == self.kind.get()).unwrap_or(0);
        let (id, kind) = (p.id, self.kind.get());
        let mut l = vec![
            choice("Categories of", p.name.clone(), ["Live TV", "Films", "Series"].map(String::from).to_vec(), at, move |a, i| { a.pages.kind.set(kinds[i]); a.pages.load(a, false); }),
            button("Show all", "", "", move |a| a.alter(move |e| edit::hide_kind(&e.db, &[id], kind, false))), button("Hide all", "", "", move |a| a.alter(move |e| edit::hide_kind(&e.db, &[id], kind, true))),
        ];
        let strip = parse_strip_list(&p.category_strip);
        for c in &k.categories {
            let id = c.id;
            l.push(switch(category_name(&c.name, c.custom_name.as_deref(), &strip), if c.parental_lock { "Locked" } else { "" }, !c.hidden, move |a, on| a.alter(move |e| edit::hide_category(&e.db, id, !on))));
            if kind == Kind::Live && !c.hidden { l.push(button("    Its channels…", "", "", move |a| channels_of(a, id))); }
        }
        l
    }
}

fn flag(title: &str, note: &str, on: bool, f: fn(&mut Settings, bool)) -> Row { switch(title, note, on, move |a, v| a.change(|s| f(s, v))) }
fn pick<T: Copy + PartialEq + 'static>(title: &str, note: &str, all: &[(T, &str)], now: T, f: fn(&mut Settings, T)) -> Row {
    let values: Vec<T> = all.iter().map(|x| x.0).collect();
    choice(title, note, all.iter().map(|x| x.1.to_string()).collect(), values.iter().position(|v| *v == now).unwrap_or(0), move |a, i| { let v = values[i]; a.change(|s| f(s, v)) })
}
fn numbers(title: &str, note: &str, all: Vec<(i64, String)>, now: i64, f: fn(&mut Settings, i64)) -> Row {
    let l: Vec<(i64, &str)> = all.iter().map(|x| (x.0, x.1.as_str())).collect();
    pick(title, note, &l, now, f)
}
fn channels_of(a: &Rc<App>, category: i64) {
    a.job(move |e| lists::manage_channels(&e.db, category, &e.settings()), |a, r| match r {
        Err(e) => a.say(e.to_string()),
        Ok(l) => {
            // Kept here so a switch shows its new state without closing the list.
            let state: Vec<Rc<Cell<bool>>> = l.iter().map(|c| Rc::new(Cell::new(!c.hidden))).collect();
            let all: Rc<Vec<_>> = Rc::new(l.into_iter().zip(state).collect());
            fn rows(all: &Rc<Vec<(lists::ChannelItem, Rc<Cell<bool>>)>>) -> Vec<Row> {
                std::iter::once(button("Done", "", "", |a| a.close_dialog())).chain(all.iter().enumerate().map(|(i, (c, on))| {
                    let (all, id) = (all.clone(), c.id);
                    switch(c.name.clone(), "", on.get(), move |a, v| { all[i].1.set(v); a.alter(move |e| edit::hide_channels(&e.db, &[id], !v)); a.dialog_rows(rows(&all), Some(i as i32 + 1)); })
                })).collect()
            }
            a.ask("Channels shown", rows(&all));
        }
    });
}

// --- Playlists ---

fn type_name(t: ProviderType) -> &'static str { match t { ProviderType::Xtream => "Xtream", ProviderType::M3u => "M3U", ProviderType::Dispatcharr => "Dispatcharr", ProviderType::Stalker => "Stalker portal", _ => "Not supported" } }

fn playlists(a: &Rc<App>, k: &Known) -> Vec<Row> {
    let mut l = vec![button("Add a playlist…", "Xtream, M3U, Dispatcharr or Stalker", "", |a| form(a, None))];
    if !a.e.keeps_logins { l.push(info("This computer has no place to keep passwords safely (a keyring), so playlists have to be signed in to again after the app closes.")); }
    if k.follows.is_some() { l.push(info("Playlists come from the TV box this app follows. Change them there.")); }
    for p in &k.playlists {
        let when = p.last_sync.map_or("not loaded yet".into(), |t| format!("updated {} {}", day(t).to_lowercase(), crate::ui::clock(t, &a.settings())));
        let note = format!("{}, {} channels, {when}{}", type_name(p.r#type), k.counts.get(&p.id).copied().unwrap_or(0), if p.enabled { "" } else { ", switched off" });
        let id = p.id;
        l.push(button(p.name.clone(), note, if Some(p.id) == a.active.get() { "In use" } else { "" }, move |a| playlist(a, id)));
    }
    if !k.playlists.is_empty() { l.push(button("Update everything now", "Playlists and guides", "", |a| a.update(true, false))); }
    let s = a.settings();
    l.push(header("Updates"));
    l.push(numbers("Update playlists every", "", UPDATE_HOURS.map(|h| (h, format!("{h} hours"))).to_vec(), s.playlist_update_hours, |s, v| s.playlist_update_hours = v));
    l.push(flag("Update playlists when the app starts", "", s.playlist_update_on_start, |s, v| s.playlist_update_on_start = v));
    l
}
/// Everything about one playlist.
fn playlist(a: &Rc<App>, id: i64) {
    a.job(move |e| Ok::<_, imd_core::Error>((e.db.provider(id)?, e.providers.in_order()?.iter().map(|p| p.id).collect::<Vec<_>>())), move |a, r| {
        let (p, order) = match r { Ok((Some(p), o)) => (p, o), Ok(_) => return, Err(e) => return a.say(e.to_string()) };
        let again = move |a: &Rc<App>, f: Box<dyn FnOnce(&crate::engine::Engine) -> imd_core::Result<()> + Send>| { a.close_dialogs(); a.job(move |e| f(e), move |a, r| { if let Err(e) = r { a.say(e.to_string()); } a.data_changed(); playlist(a, id); }); };
        let save = move |a: &Rc<App>, p: ProviderRow| again(a, Box::new(move |e| e.save_playlist(&p)));
        let mut l = vec![];
        if Some(id) != a.active.get() && p.enabled { l.push(button("Use this playlist", "Its channels open first", "", move |a| again(a, Box::new(move |e| e.providers.set_active(id))))); }
        l.push(button("Update now", "", "", move |a| { a.close_dialogs(); load(a, id); }));
        { let p = p.clone(); l.push(button("Edit…", "Address, login and name", "", move |a| { a.close_dialogs(); form(a, Some(p.clone())); })); }
        { let q = p.clone(); l.push(switch("Switched on", "Off: kept, but not shown or updated", p.enabled, move |a, on| save(a, ProviderRow { enabled: on, ..q.clone() }))); }
        for (k, t) in [(Kind::Live, "Load live TV"), (Kind::Movie, "Load films"), (Kind::Series, "Load series")] {
            let q = p.clone();
            l.push(switch(t, "", p.loads(k), move |a, on| {
                let last = Kind::ALL.iter().filter(|x| q.loads(**x)).count() == 1;
                if !on && last { return a.say("A playlist has to load something"); }
                if !on { return again(a, Box::new(move |e| e.providers.stop_loading(id, k))); }
                let off = q.content_off.split(',').filter(|x| !x.is_empty() && *x != k.name()).collect::<Vec<_>>().join(",");
                save(a, ProviderRow { content_off: off, last_sync: None, ..q.clone() });
                a.say("Update the playlist to load it");
            }));
        }
        { let q = p.clone(); l.push(switch("Merge duplicate channels here", "When merging is on under Live TV", p.merge_on, move |a, on| save(a, ProviderRow { merge_on: on, ..q.clone() }))); }
        for (t, now, chan) in [("Leave out of channel names…", &p.name_strip, true), ("Leave out of category names…", &p.category_strip, false)] {
            let (q, was) = (p.clone(), now.clone());
            l.push(button(t, "Words to leave out, with commas between", now.clone(), move |a| { let q = q.clone(); a.close_dialogs(); a.prompt("Leave out of names", "UK:, |EN|", &was, move |a, t| { let mut q = q.clone(); if chan { q.name_strip = t } else { q.category_strip = t } save(a, q); }); }));
        }
        { let q = p.clone(); let steps: Vec<i64> = status::offset_steps().collect(); let at = steps.iter().position(|s| *s == p.catch_up_offset_minutes).unwrap_or(steps.len() / 2);
          l.push(choice("Catch-up times", "If past programmes start too early or late", steps.iter().map(|m| status::format_offset(*m)).collect(), at, move |a, i| save(a, ProviderRow { catch_up_offset_minutes: steps[i], ..q.clone() }))); }
        if order.len() > 1 { for (t, by) in [("Move up", -1i64), ("Move down", 1)] { let o = order.clone(); l.push(button(t, "In the list of playlists", "", move |a| { let mut o = o.clone(); let i = o.iter().position(|x| *x == id).unwrap_or(0) as i64; let j = (i + by).clamp(0, o.len() as i64 - 1); o.swap(i as usize, j as usize); again(a, Box::new(move |e| e.providers.set_order(&o))); })); } }
        { let n = p.name.clone(); l.push(button("Remove…", "", "", move |a| { a.close_dialogs(); a.confirm(&format!("Remove {n}?"), "Its channels, favourites and watch history go too. The provider isn't told.", "Remove", move |a| { a.play.left(a); a.alter(move |e| e.remove(id)); }); })); }
        l.push(button("Close", "", "", |a| a.close_dialogs()));
        a.ask(&p.name, l);
    });
}

const TYPES: [ProviderType; 4] = [ProviderType::Xtream, ProviderType::M3u, ProviderType::Dispatcharr, ProviderType::Stalker];
/// The fields of the add and edit form. They outlive a change of type and a failed try.
#[derive(Clone)]
struct Fields { kind: Rc<Cell<ProviderType>>, name: Text, url: Text, user: Text, pass: Text, agent: Text, guides: Text, off: Rc<RefCell<HashSet<Kind>>>, old: Option<ProviderRow> }

pub fn form(a: &Rc<App>, old: Option<ProviderRow>) {
    let o = old.clone().unwrap_or_default();
    let t = |s: &Option<String>| text(s.clone().unwrap_or_default());
    // A portal keeps serial, device ids and model together; the form shows the serial.
    let f = Fields { kind: Rc::new(Cell::new(o.r#type)), name: text(o.name.clone()), url: text(o.url.clone()), user: t(&o.username), pass: text(o.password.as_deref().unwrap_or("").split('\n').next().unwrap_or("")), agent: t(&o.user_agent), guides: text(""), off: Default::default(), old };
    ask_form(a, &f, "");
}
fn ask_form(a: &Rc<App>, f: &Fields, wrong: &str) { let g = f.clone(); a.ask_with(if f.old.is_some() { "Edit playlist" } else { "Add a playlist" }, form_rows(f, wrong), None, Some(Rc::new(move |a| save_form(a, &g))), None); }
fn form_rows(f: &Fields, wrong: &str) -> Vec<Row> {
    let k = f.kind.get();
    let mut l = vec![];
    if !wrong.is_empty() { l.push(info(wrong)); }
    if f.old.is_none() { let g = f.clone(); l.push(choice("Type", "", TYPES.map(|t| type_name(t).to_string()).to_vec(), TYPES.iter().position(|t| *t == k).unwrap_or(0), move |a, i| { g.kind.set(TYPES[i]); a.dialog_rows(form_rows(&g, ""), Some(0)); })); }
    match k {
        ProviderType::M3u => {
            l.push(field("Playlist address", "http://… or the full path of a file", f.old.is_some(), &f.url));
            if f.old.is_none() { l.push(field("Guide addresses", "Optional: XMLTV, with spaces between", false, &f.guides)); }
        }
        ProviderType::Dispatcharr => { l.push(field("Server address", "http://192.168.1.10:9191", false, &f.url)); l.push(field("API key", "Optional", true, &f.pass)); }
        ProviderType::Stalker => { l.push(field("Portal address", "http://portal.example/c/", false, &f.url)); l.push(field("MAC address", "00:1A:79:…", false, &f.user)); l.push(field("Serial number", "Optional", false, &f.pass)); }
        _ => { l.push(field("Server address", "http://server.example:8080", false, &f.url)); l.push(field("Username", "", false, &f.user)); l.push(field("Password", "", true, &f.pass)); }
    }
    l.push(field("User agent", "Optional", false, &f.agent));
    l.push(field("Name", "Optional", false, &f.name));
    if f.old.is_none() {
        for (k, t) in [(Kind::Live, "Load live TV"), (Kind::Movie, "Load films"), (Kind::Series, "Load series")] {
            let g = f.clone();
            l.push(switch(t, "", !f.off.borrow().contains(&k), move |a, on| {
                { let mut o = g.off.borrow_mut(); if on { o.remove(&k); } else if o.len() < 2 { o.insert(k); } }
                a.dialog_rows(form_rows(&g, ""), Some(a.win().get_dialog_current()));
            }));
        }
    }
    let g = f.clone();
    l.push(button("Save", "", "", move |a| save_form(a, &g)));
    l.push(button("Cancel", "", "", |a| a.cancel_dialog()));
    l
}
fn save_form(a: &Rc<App>, f: &Fields) {
    let get = |t: &Text| t.borrow().clone();
    let typed = Typed { kind: f.kind.get(), name: get(&f.name), url: get(&f.url), user: get(&f.user), pass: get(&f.pass), agent: get(&f.agent), guides: get(&f.guides), off: Kind::ALL.iter().filter(|k| f.off.borrow().contains(k)).map(|k| k.name()).collect::<Vec<_>>().join(",") };
    let p = match playlist_of(&typed, f.old.as_ref()) { Ok(p) => p, Err(e) => return a.dialog_rows(form_rows(f, &e), None) };
    a.close_dialog();
    let old = f.old.clone();
    if let Some(o) = &old && *o == (ProviderRow { name: o.name.clone(), ..p.clone() }) { return a.alter(move |e| e.providers.update(&p)); }
    let g = f.clone();
    // Nothing is kept of a playlist that couldn't be loaded; one being edited goes back to how it was.
    FAILED.set(Some(Rc::new(move |a, why| ask_form(a, &g, &format!("{}. Nothing was saved.", why.trim_end_matches('.'))))));
    let undo = old.clone();
    a.job(move |e| match &old { Some(_) => e.providers.update(&p).map(|_| p.id), None => e.providers.add(&p) }, move |a, r| match r {
        Err(e) => a.say(e.to_string()),
        Ok(id) => load_new(a, id, undo),
    });
}
fn load(a: &Rc<App>, id: i64) {
    a.job(move |e| { let r = e.load(id, &App::busy); if r.is_ok() { e.load_guide(id, &App::busy); } r }, |a, r| { a.win().set_busy(Default::default()); match r { Ok(()) => a.say("Updated"), Err(e) => a.say(e.to_string()) } a.images.try_again(); a.data_changed(); });
}
fn load_new(a: &Rc<App>, id: i64, undo: Option<ProviderRow>) {
    let said = a.ask("Loading the playlist", vec![info("Connecting…")]);
    let new = undo.is_none();
    a.job(move |e| {
        let r = e.load(id, &|t| crate::ui::post(move |a| { a.tell_in(said, vec![info(sentence(&t))]); }));
        if let Err(x) = r {
            // Taken back before anything else sees it.
            let back = match &undo { Some(o) => e.providers.update(o), None => e.remove(id) };
            if let Err(b) = back { log::warn!("not undone: {b}"); }
            return Err(x);
        }
        if new && lists::has_channels(&e.db, id)? { e.providers.set_active(id)?; }
        Ok(())
    }, move |a, r| {
        let watched = a.close_one(said);
        let failed = FAILED.take();
        match r {
            Err(e) => { a.data_changed(); if let Some(f) = failed.filter(|_| watched) { f(a, &e.to_string()); } else { a.say(format!("The playlist wasn't added. {e}")); } }
            Ok(()) => {
                a.data_changed();
                if new && watched { a.go(Page::Live); }
                a.say("The playlist is ready. Its guide is loading.");
                a.job(move |e| e.load_guide(id, &App::busy), |a, _| { a.win().set_busy(Default::default()); a.data_changed(); });
            }
        }
    });
}
// Kept on this thread: what was typed isn't sent about.
thread_local! { static FAILED: RefCell<Option<Rc<dyn Fn(&Rc<App>, &str)>>> = const { RefCell::new(None) }; }
fn sentence(t: &str) -> String { let mut c = t.chars(); c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect::<String>() + "…") }

// --- The other pages ---

/// Here and on SportsHub's own page.
pub fn sports(s: &Settings) -> Vec<Row> {
    let mut l = vec![
        header("Games"),
        flag("Show SportsHub", "The SportsHub tab in the top menu. Scores are only fetched while it is open.", s.sports_tab, |s, v| s.sports_tab = v),
        flag("Game Reminders", "A popup 5 minutes before a followed team plays. Scores are then fetched while the app is open", s.sports_reminders, |s, v| s.sports_reminders = v),
        flag("Spoiler-Free", "Hide scores, results, match events and recent form", s.spoiler_free, |s, v| s.spoiler_free = v),
        flag("Followed Games Only", "The list only shows the leagues and teams you follow", s.sports_followed_only, |s, v| s.sports_followed_only = v),
        flag("Today's Results", "Keep a favourite team's game in the favourites box after full time", s.sports_team_results, |s, v| s.sports_team_results = v),
        header("Preview"),
        flag("Preview Fade", "Fade the preview into the background, like the TV guide. Off: a framed box.", s.sports_preview_fade, |s, v| s.sports_preview_fade = v),
        flag("Preview on Focus", "Resting on a game switches the preview to it. Off: right-click a game and choose Preview.", s.sports_focus_preview, |s, v| s.sports_focus_preview = v),
        header("Sports"),
    ];
    for sport in imd_core::sports::Sport::ALL {
        let key = sport.key();
        l.push(switch(sport.name(), "Listed in Change sport", s.sports.iter().any(|k| k == key), move |a, on| {
            if !on && a.settings().sports.iter().filter(|k| *k != key).count() == 0 { return a.say("SportsHub needs at least one sport"); }
            a.change(|s| { s.sports.retain(|k| k != key); if on { s.sports.push(key.into()); } });
        }));
    }
    l
}

fn languages(a: &Rc<App>, s: &Settings, k: &Known) -> Vec<Row> {
    let Some(p) = a.active.get() else { return vec![info("Add a playlist first.")] };
    let lang = a.e.language.clone();
    let mut l = vec![switch(format!("Only channels in {lang}"), "Hides live categories of other countries, also new ones", s.match_tv_language, move |a, on| {
        let lang = lang.clone();
        a.alter(move |e| { e.change(|s| s.match_tv_language = on)?; edit::match_language(&e.db, p, &lang, on, true) });
    })];
    // Other is only listed to bring back what it hid, once it has no live channels.
    for c in &k.countries {
        let country = c.country.clone();
        l.push(switch(countries::country_label(c.country.as_deref()), format!("{} channels", c.channels), !c.hidden, move |a, on| { let c = country.clone(); a.alter(move |e| edit::hide_countries(&e.db, p, &[c.as_deref()], !on)); }));
    }
    l
}
fn guide(s: &Settings, k: &Known) -> Vec<Row> {
    let mut l = vec![
        button("Update the guide now", "", "", |a| { a.job(|e| e.update_guides(&App::busy), |a, r| { a.win().set_busy(Default::default()); if let Err(e) = r { a.say(e.to_string()); } a.data_changed(); }); }),
        numbers("Update the guide every", "", UPDATE_HOURS.map(|h| (h, format!("{h} hours"))).to_vec(), s.epg_update_interval_hours, |s, v| s.epg_update_interval_hours = v),
        flag("Update when the app starts", "", s.epg_update_on_start, |s, v| s.epg_update_on_start = v),
        flag("Update after a playlist changes", "", s.epg_update_on_playlist_change, |s, v| s.epg_update_on_playlist_change = v),
        numbers("Days to keep ahead", "", (1..=14).map(|d| (d, d.to_string())).collect(), s.epg_days_to_keep, |s, v| s.epg_days_to_keep = v),
        numbers("Past days to keep", "", (0..=7).map(|d| (d, d.to_string())).collect(), s.epg_past_days, |s, v| s.epg_past_days = v),
        flag("Use a similar channel's guide", "For a channel that has none", s.borrow_sibling_guide, |s, v| s.borrow_sibling_guide = v),
        switch("Open guides", "Free guides from epgshare01.online, for channels the playlist has none for", s.guide_kinds.contains(&GuideKind::OpenSource), |a, on| a.change(|s| { s.guide_kinds.retain(|g| *g != GuideKind::OpenSource); if on { s.guide_kinds.push(GuideKind::OpenSource); } })),
        flag("Open guides for every playlist", "Off: only the one in use", s.open_guides_all, |s, v| s.open_guides_all = v),
        button("Empty the guide…", "", "", |a| a.confirm("Empty the guide?", "It is read again at the next update.", "Empty it", |a| a.alter(|e| status::clear_guide(&e.db)))),
        header("Guides"),
        button("Add a guide…", "An XMLTV address, for the playlist in use", "", |a| { let Some(p) = a.active.get() else { return a.say("Add a playlist first") }; a.prompt("Guide address", "http://…/guide.xml.gz", "", move |a, t| {
            if !url::Url::parse(&t).is_ok_and(|u| matches!(u.scheme(), "http" | "https")) { return a.say("Enter the full address, starting with http:// or https://"); }
            a.alter(move |e| e.providers.add_epg_source(p, &t, None).map(|_| ()));
            a.say("Added. Update the guide to read it");
        }); }),
    ];
    for (of, g) in &k.sources {
        let (id, name, minutes) = (g.id, guide_name(g), g.offset_minutes);
        let note = format!("{of}. {}", g.last_status.clone().unwrap_or("Not read yet".into()));
        l.push(button(name.clone(), note, if minutes == 0 { String::new() } else { status::format_offset(minutes) }, move |a| {
            let steps: Vec<i64> = status::offset_steps().collect();
            let at = steps.iter().position(|m| *m == minutes).unwrap_or(steps.len() / 2);
            a.ask(&name, vec![
                choice("Times", "Moves every programme of this guide", steps.iter().map(|m| status::format_offset(*m)).collect(), at, move |a, i| { let m = steps[i]; a.close_dialogs(); a.alter(move |e| e.db.tx(|c| c.execute("UPDATE epg_source SET offsetMinutes = ? WHERE id = ?", (m, id)).map(|_| ()))); }),
                button("Remove", "", "", move |a| { a.close_dialogs(); a.alter(move |e| e.providers.remove_epg_source(id)); }), button("Close", "", "", |a| a.close_dialog()),
            ]);
        }));
    }
    l
}
/// Never its address: that can hold the login.
fn guide_name(g: &EpgSourceRow) -> String { g.name.clone().or_else(|| url::Url::parse(&g.url).ok().and_then(|u| u.host_str().map(Into::into))).unwrap_or("Guide".into()) }

fn logo_row(s: &Settings) -> Row {
    use LogoKind::*;
    let orders: Vec<(Vec<LogoKind>, &str)> = vec![(vec![Playlist, OpenSource], "Playlist's, then open logos"), (vec![OpenSource, Playlist], "Open logos, then playlist's"), (vec![Playlist], "Playlist's only"), (vec![OpenSource, Pack, Epg, Playlist], "Open logos, pack, guide, playlist's"), (vec![Pack, Playlist, OpenSource], "Pack, playlist's, open logos")];
    let at = orders.iter().position(|o| o.0 == s.logo_order).unwrap_or(0);
    choice("Channel logos", "Open logos come from the tv-logo project", orders.iter().map(|o| o.1.to_string()).collect(), at, move |a, i| { let o = orders[i].0.clone(); a.change(|s| s.logo_order = o); a.job(|e| { let s = e.settings(); let r = e.providers.active(); if let Ok(Some(p)) = r && s.logo_order.contains(&OpenSource) { let _ = e.logos.refresh(&e.db, p, s.logo_countries.as_deref()); } }, |a, _| a.data_changed()); })
}
fn playback(a: &Rc<App>, s: &Settings) -> Vec<Row> {
    let language = |none: String, now: &Option<String>, f: fn(&mut Settings, Option<String>), title: &str| {
        let at = now.as_ref().and_then(|n| LANGUAGES.iter().position(|l| l.0 == n)).map_or(0, |i| i + 1);
        choice(title, "", std::iter::once(none).chain(LANGUAGES.iter().map(|l| l.2.to_string())).collect(), at, move |a, i| { let v = i.checked_sub(1).map(|i| LANGUAGES[i].0.to_string()); a.change(|s| f(s, v)); })
    };
    let seconds = |l: &[i64], none: &str| l.iter().map(|&n| (n, if n == 0 { none.into() } else { format!("{n} seconds") })).collect::<Vec<_>>();
    vec![
        pick("Picture shape", "", &[(VideoAspect::Auto, "As sent"), (VideoAspect::Wide, "16:9"), (VideoAspect::Standard, "4:3"), (VideoAspect::Fill, "Fill the screen")], s.video_aspect, |s, v| s.video_aspect = v),
        numbers("Buffer", "More helps an unsteady connection, but channels change more slowly", seconds(&[0, 2, 5, 10, 20, 30], "By itself"), s.buffer_seconds, |s, v| s.buffer_seconds = v),
        numbers("Sound delay", "If lips and voices don't match", (-20..=20).map(|n| (n * 50, format!("{} ms", n * 50))).collect(), s.audio_delay_ms, |s, v| s.audio_delay_ms = v),
        numbers("Controls go away after", "", seconds(&[3, 5, 8, 10, 15], ""), s.info_bar_sec, |s, v| s.info_bar_sec = v),
        numbers("Back button skips", "", seconds(&[0, 5, 10, 15, 30, 60], "10 seconds (as usual)"), s.skip_back_s, |s, v| s.skip_back_s = v),
        numbers("Forward button skips", "", seconds(&[0, 10, 15, 30, 60, 120], "30 seconds (as usual)"), s.skip_forward_s, |s, v| s.skip_forward_s = v),
        header("Subtitles and sound"),
        flag("Subtitles on live TV", "", s.live_subtitles_on, |s, v| s.live_subtitles_on = v),
        flag("Subtitles on films and series", "", s.subtitles_on, |s, v| s.subtitles_on = v),
        language(format!("This computer's ({})", a.e.language), &s.subtitle_language, |s, v| s.subtitle_language = v, "Subtitle language"),
        flag("Dark box behind subtitles", "", s.subtitle_background, |s, v| s.subtitle_background = v),
        language("The film's own".into(), &s.vod_audio_language, |s, v| s.vod_audio_language = v, "Film and series sound"),
    ]
}
fn parental(s: &Settings) -> Vec<Row> {
    let set = |title: &'static str, hint: &'static str, word: bool| move |a: &Rc<App>| a.prompt_secret(title, hint, move |a, t| {
        let ok = if word { t.trim().chars().count() >= 4 } else { (4..=8).contains(&t.len()) && t.chars().all(|c| c.is_ascii_digit()) };
        if !ok { return a.say(if word { "Use at least 4 letters" } else { "Use 4 to 8 digits" }); }
        match pin_hash(&t) { Err(e) => a.say(e.to_string()), Ok(h) => { a.change(|s| if word { s.parental_word = Some(h) } else { s.parental_pin = Some(h); s.parental_on = true }); a.say(if word { "Backup word set" } else { "PIN set" }); } }
    });
    if s.parental_pin.is_none() { return vec![info("A PIN keeps locked categories, channels and programmes from being watched without it. It is not a safe: someone who can use this computer's files can get round it."), button("Set a PIN…", "4 to 8 digits", "", set("Choose a PIN", "4 to 8 digits", false))]; }
    // Everything here asks for the PIN: whoever can change it could switch it off.
    let guarded = |r: Row| r.guarded();
    vec![
        flag("Parental controls", "", s.parental_on, |s, v| s.parental_on = v),
        button("Change the PIN…", "", "", set("Choose a PIN", "4 to 8 digits", false)), button("Backup word…", "Opens it if the PIN is forgotten", if s.parental_word.is_some() { "Set" } else { "Not set" }, set("Choose a backup word", "At least 4 letters", true)),
        pick("Lock programmes rated", "By the guide's age ratings", &[(AgeLimit::Pg, "PG and up"), (AgeLimit::A12, "12 and up"), (AgeLimit::A15, "15 and up"), (AgeLimit::A18, "18 and up")], s.age_limit, |s, v| s.age_limit = v),
        flag("Lock programmes with no rating", "", s.lock_unrated, |s, v| s.lock_unrated = v),
        pick("Ask for the PIN", "", &[(UnlockFor::App, "Once, until the app closes"), (UnlockFor::Programme, "For each programme"), (UnlockFor::EveryTime, "Every time")], s.unlock_for, |s, v| s.unlock_for = v),
        flag("Ask before opening settings", "", s.lock_settings, |s, v| s.lock_settings = v),
    ].into_iter().map(guarded).chain([info("Lock a category or a channel from its menu: right-click it.")]).collect()
}

fn boxes(s: &Settings, k: &Known) -> Vec<Row> {
    let mut l = vec![header("Backup"), button("Restore a backup…", "One saved by IMD TV on a TV box", "", |a| pick_file(a, "Backup", &["json", "backup", "txt"], restore_file))];
    l.push(header("TV box"));
    match &k.follows {
        Some(f) => {
            let when = f.last_synced.map_or("Nothing copied yet".into(), |t| format!("Last copied {} {}", day(t).to_lowercase(), crate::ui::clock(t, s)));
            l.push(info(format!("This app follows {}. {when}.", f.name)));
            l.push(button("Copy now", "", "", |a| copy(a, true)));
            l.push(button("Stop following…", "", "", |a| a.confirm("Stop following?", "What was copied stays, and playlists can be changed here again.", "Stop following", |a| a.alter(|e| client::forget(&e.db)))));
        }
        None => {
            l.push(info("Copies playlists, favourites, categories and settings from an IMD TV box on this network. On the box, open Settings, Sync, and let another device follow it."));
            l.push(button("Find TV boxes…", "", "", find_boxes));
        }
    }
    l
}
/// At the start, over the form for a first playlist.
pub fn damaged(a: &Rc<App>) {
    a.ask("Your playlists couldn't be read", vec![info("The file they were kept in is damaged. It was set aside, and the app starts again without it. A backup from a TV box brings playlists, favourites and settings back."),
        button("Restore a backup…", "", "", |a| { a.close_dialogs(); pick_file(a, "Backup", &["json", "backup", "txt"], restore_file); }), button("Start again", "", "", |a| a.close_dialog())]);
}
/// The system's own window; it waits on its own thread where the system allows that.
fn pick_file(a: &Rc<App>, what: &str, ends: &[&str], f: fn(&Rc<App>, std::path::PathBuf)) {
    let d = rfd::FileDialog::new().add_filter(what, ends).add_filter("All files", &["*"]);
    #[cfg(target_os = "macos")] if let Some(p) = d.pick_file() { f(a, p); }
    #[cfg(not(target_os = "macos"))] a.job(move |_| d.pick_file(), move |a, p| if let Some(p) = p { f(a, p) });
}
fn restore_file(a: &Rc<App>, p: std::path::PathBuf) {
    a.job(move |_| std::fs::read(&p).map_err(imd_core::Error::from).and_then(|b| Backup::parse(&b)), |a, r| match r {
        Err(e) => a.say(e.to_string()),
        Ok(b) => { let n = b.playlists.len(); let b = Arc::new(b); a.confirm("Restore this backup?", &format!("It has {n} playlist{}. Playlists here with the same address take its settings; others stay.", if n == 1 { "" } else { "s" }), "Restore", move |a| restore(a, b.clone(), HashMap::new())) }
    });
}
fn restore(a: &Rc<App>, b: Arc<Backup>, logins: HashMap<usize, Login>) {
    let said = a.ask("Restoring", vec![info("Reading the backup…")]);
    let c = b.clone();
    a.job(move |e| {
        let say = |t: String| crate::ui::post(move |a| { a.tell_in(said, vec![info(sentence(&t))]); });
        let r = imd_core::backup::restore::restore(&e.db, &e.providers, &c, &e.settings(), &logins, &e.sync_options(), &mut |n, st| say(format!("{n}: {}", crate::engine::stage_text(&st))))?;
        e.after_restore(&r, &say)?;
        Ok::<_, imd_core::Error>(r)
    }, move |a, r| {
        a.close_one(said);
        a.data_changed();
        match r {
            Err(e) => a.say(e.to_string()),
            Ok(r) => {
                if let Some((i, name)) = r.need_login.first().cloned() { return ask_login(a, b, i, name, r.need_login.len()); }
                let mut l = vec![info(format!("{} things were restored{}.", r.applied, if r.skipped > 0 { format!(", {} no longer exist in the playlists", r.skipped) } else { String::new() }))];
                if !r.failed.is_empty() { l.push(info(format!("Couldn't be loaded: {}", r.failed.join(", ")))); }
                if !r.unsupported.is_empty() { l.push(info(format!("This app can't use these yet: {}", r.unsupported.join(", ")))); }
                l.push(button("Done", "", "", |a| a.close_dialogs()));
                a.ask("Restored", l);
            }
        }
    });
}
/// Backups can be saved without logins: each is asked for, then only that playlist is still to come.
fn ask_login(a: &Rc<App>, b: Arc<Backup>, i: usize, name: String, left: usize) {
    let (u, p) = (text(""), text(""));
    let go: Do = { let (u, p) = (u.clone(), p.clone()); Rc::new(move |a| { let l = Login::new(u.borrow().trim(), p.borrow().as_str()); a.close_dialogs(); restore(a, b.clone(), HashMap::from([(i, l)])); }) };
    let ok = go.clone();
    a.ask_with(&format!("Sign in to {name}"), vec![info(if left > 1 { format!("The backup has no logins. {left} playlists need one.") } else { "The backup has no login for it.".into() }), field("Username", "", false, &u), field("Password", "", true, &p), button("Restore it", "", "", move |a| go(a)), button("Leave it out", "", "", |a| a.cancel_dialog())], None, Some(ok), None);
}
fn find_boxes(a: &Rc<App>) {
    let said = a.ask("TV boxes", vec![info("Looking on this network…"), button("Cancel", "", "", |a| a.cancel_dialog())]);
    a.job(|_| discover::boxes(Duration::from_secs(4)), move |a, l| {
        let mut rows: Vec<Row> = l.into_iter().map(|b| { let note = format!("{}:{}", b.host, b.port); button(b.name.clone(), note, "", move |a| hello(a, b.clone())) }).collect();
        if rows.is_empty() { rows.push(info("None found. The box and this computer must be on the same network, with sync open on the box.")); }
        rows.push(button("Look again", "", "", |a| { a.close_dialogs(); find_boxes(a); }));
        rows.push(button("Cancel", "", "", |a| a.cancel_dialog()));
        a.tell_in(said, rows);
    });
}
fn my_name() -> String { std::env::var("HOSTNAME").or_else(|_| std::env::var("COMPUTERNAME")).ok().or_else(|| std::fs::read_to_string("/etc/hostname").ok()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or("Computer".into()) }
fn hello(a: &Rc<App>, b: FoundBox) {
    let c = b.clone();
    a.job(move |e| client::hello(&e.http, &my_name(), &c), move |a, r| {
        a.close_dialogs();
        if let Err(e) = r { return a.say(e.to_string()); }
        a.prompt(&format!("Code shown on {}", b.name), "Code", "", move |a, code| {
            let b = b.clone();
            a.ask("How to copy", vec![
                { let (b, c) = (b.clone(), code.clone()); button("Follow it", "This app becomes a copy: playlists it doesn't have are removed here", "", move |a| pair(a, b.clone(), c.clone(), true)) },
                { let (b, c) = (b.clone(), code.clone()); button("Copy once", "Playlists it doesn't have are removed here, then both go their own way", "", move |a| pair(a, b.clone(), c.clone(), false)) },
                button("Cancel", "", "", |a| a.cancel_dialog()),
            ]);
        });
    });
}
fn pair(a: &Rc<App>, b: FoundBox, code: String, stay: bool) {
    a.close_dialogs();
    a.job(move |e| client::pair(&e.db, &e.http, &my_name(), &b, &code), move |a, r| match r { Err(e) => a.say(e.to_string()), Ok(()) => copy(a, stay) });
}
fn copy(a: &Rc<App>, stay: bool) {
    a.play.left(a);
    let said = a.ask("Copying from the TV box", vec![info("Asking for its playlists…")]);
    a.job(move |e| {
        let r = e.follow(true, &|t| crate::ui::post(move |a| { a.tell_in(said, vec![info(sentence(&t))]); }));
        // Copied once, or not at all: it isn't followed.
        if !stay && let Err(x) = client::forget(&e.db) { log::warn!("still paired: {x}"); }
        r
    }, move |a, r| { a.close_one(said); a.data_changed(); a.say(match r { Ok(_) => "Copied from the TV box".into(), Err(e) => e.to_string() }); });
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn a_guide_is_never_called_by_its_address() {
        let g = EpgSourceRow { url: "http://h.example/xmltv.php?username=me&password=secret".into(), ..Default::default() };
        assert_eq!(guide_name(&g), "h.example");
        assert_eq!(guide_name(&EpgSourceRow { url: "secret".into(), ..Default::default() }), "Guide");
        assert_eq!(sentence("loading films"), "Loading films…");
    }
}
