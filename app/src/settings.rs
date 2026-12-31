//! The settings pages: 1.5's groups, pages, names and words, for what this app can do so far. What it can't yet is listed too, greyed.
use crate::tr::tr;
use crate::{Page, RailRow, engine::{Typed, playlist_of}, look, ui::{App, Do, Form, Row, Text, button, choice, day, field, header, info, later, switch, text}};
use imd_core::{backup::file::Backup, db::rows::{CategoryRow, CustomGroupRow, EpgSourceRow, ProviderRow}, edit, epg::{matcher, status}, follow::{client, discover::{self, FoundBox}, master::{self, Master}}, lists, logos::LogoPacks, model::*, names::{countries, display_name::{category_name, display_name, parse_strip_list}, logo_key::{LOGO_FOLDERS, LOGO_REGIONS}}, parental::pin_hash, secrets::Login, settings::*, source::xtream::Account};
use slint::{ModelRc, VecModel};
use std::{cell::{Cell, RefCell}, collections::{HashMap, HashSet}, rc::Rc, sync::Arc, time::Duration};

/// Keyboard is 1.5's Remote Control.
pub const SECTIONS: [&str; 15] = ["Playlists & Servers", "Home", "Live TV", "TV Guide (EPG)", "Channels & Categories", "Movies & Series", "Recording & Live Pause", "Picture & Sound", "Appearance", "Keyboard", "Parental Controls", "SportsHub", "App", "Backup & Sync", "About"];

/// Two letters, three letters, name.
pub const LANGUAGES: &[(&str, &str, &str)] = &[("ar", "ara", "Arabic"), ("bg", "bul", "Bulgarian"), ("cs", "cze", "Czech"), ("da", "dan", "Danish"), ("nl", "dut", "Dutch"), ("en", "eng", "English"), ("et", "est", "Estonian"),
    ("fi", "fin", "Finnish"), ("fr", "fre", "French"), ("de", "ger", "German"), ("el", "gre", "Greek"), ("he", "heb", "Hebrew"), ("hi", "hin", "Hindi"), ("hr", "hrv", "Croatian"), ("hu", "hun", "Hungarian"), ("id", "ind", "Indonesian"),
    ("it", "ita", "Italian"), ("ja", "jpn", "Japanese"), ("ko", "kor", "Korean"), ("no", "nor", "Norwegian"), ("fa", "per", "Persian"), ("pl", "pol", "Polish"), ("pt", "por", "Portuguese"), ("ro", "rum", "Romanian"),
    ("ru", "rus", "Russian"), ("sk", "slo", "Slovak"), ("es", "spa", "Spanish"), ("sv", "swe", "Swedish"), ("th", "tha", "Thai"), ("tr", "tur", "Turkish")];

/// What a page needs from the database, read before it is shown.
#[derive(Default)]
struct Known {
    playlists: Vec<ProviderRow>, servers: Vec<ProviderRow>, counts: HashMap<i64, i64>, categories: Vec<(CategoryRow, i64)>, countries: Vec<edit::CountryCount>, sources: Vec<(i64, EpgSourceRow)>, follows: Option<client::Following>, followers: Option<Vec<master::Follower>>,
    groups: Vec<CustomGroupRow>, folders: Vec<&'static str>, logos: HashMap<String, usize>, packed: i64, names: Vec<String>,
}
impl Known { fn active(&self, a: &App) -> Option<&ProviderRow> { self.playlists.iter().find(|p| Some(p.id) == a.active.get()) } }

/// `path`: the open page, by the names on the way to it ("Appearance/App/Top Menu"). `was`: the row left at each step, to go back to.
pub fn sections(s: &Settings) -> Vec<&'static str> { SECTIONS.into_iter().filter(|x| !s.on("simpleMode") || ["Playlists & Servers", "App", "About"].contains(x)).collect() }
#[derive(Default)]
pub struct Pages { path: RefCell<String>, was: RefCell<Vec<i32>>, known: RefCell<Known>, asked: Cell<u64>, pub form: Form }

const KINDS: [(Kind, &str); 3] = [(Kind::Live, "Live"), (Kind::Movie, "Movies"), (Kind::Series, "Series")];

fn names(path: &str) -> ModelRc<slint::SharedString> { ModelRc::from(Rc::new(VecModel::from(path.split('/').map(|p| tr(&p.replace('\u{2215}', "/")).into()).collect::<Vec<slint::SharedString>>()))) }

impl Pages {
    pub fn begin(&self, a: &Rc<App>) {
        self.list(a);
        *self.path.borrow_mut() = SECTIONS[0].into();
    }
    pub fn open(&self, a: &Rc<App>) { let p = self.path.borrow().split('/').next().unwrap_or("").to_string(); self.show(a, &p); }
    /// The sections; those of Simple Mode are few.
    fn list(&self, a: &Rc<App>) {
        let l = sections(&a.settings());
        a.win().set_sections(ModelRc::from(Rc::new(VecModel::from(l.iter().map(|s| RailRow { text: tr(s).into(), ..Default::default() }).collect::<Vec<_>>()))));
        a.win().set_section(l.iter().position(|s| *s == self.path.borrow().split('/').next().unwrap_or("")).unwrap_or(0) as i32);
    }
    /// The names of the sections and of the page open, in another language.
    pub fn reread(&self, a: &Rc<App>) { self.list(a); a.win().set_section_path(names(&self.path.borrow())); }
    pub fn pick(&self, a: &Rc<App>, i: i32) { let l = sections(&a.settings()); self.show(a, l[i.clamp(0, l.len() as i32 - 1) as usize]); }
    /// Opens a page by its path. False: its first part is no section.
    pub fn show(&self, a: &Rc<App>, path: &str) -> bool {
        let first = path.split('/').next().unwrap_or("");
        let Some(i) = sections(&a.settings()).iter().position(|s| *s == first) else { return false };
        self.was.borrow_mut().resize(path.matches('/').count(), -1);
        self.turn(a, i as i32, path, -1);
        true
    }
    fn turn(&self, a: &Rc<App>, section: i32, path: &str, at: i32) {
        *self.path.borrow_mut() = path.into();
        let w = a.win();
        w.set_section(section);
        w.invoke_show_section(section);
        w.set_section_path(names(path));
        w.set_settings_current(-1);
        w.set_settings(self.form.show(vec![]));
        w.invoke_top_settings();
        self.load(a, Some(at));
    }
    /// A page within the open one.
    fn enter(&self, a: &Rc<App>, name: &str) {
        let w = a.win();
        self.was.borrow_mut().push(w.get_settings_current());
        // "SMB / NAS" is one part of the path, not two.
        let path = format!("{}/{}", self.path.borrow(), name.replace('/', "\u{2215}"));
        self.turn(a, w.get_section(), &path, -1);
    }
    /// To the page `below` its section on the way to the open one.
    pub fn up_to(&self, a: &Rc<App>, below: i32) {
        let path = self.path.borrow().split('/').take(below.max(0) as usize + 1).collect::<Vec<_>>().join("/");
        let at = { let mut was = self.was.borrow_mut(); let at = was.get(below.max(0) as usize).copied().unwrap_or(-1); was.truncate(below.max(0) as usize); at };
        self.turn(a, a.win().get_section(), &path, at);
    }
    /// Out of a page within another; false when none is open.
    pub fn back(&self, a: &Rc<App>) -> bool {
        let Some(up) = self.path.borrow().rsplit_once('/').map(|p| p.0.to_string()) else { return false };
        let at = self.was.borrow_mut().pop().unwrap_or(-1);
        self.turn(a, a.win().get_section(), &up, at);
        true
    }
    /// After a change: the same page, as it is now.
    pub fn refresh(&self, a: &Rc<App>) { if a.win().get_page() == Page::Settings { self.load(a, None); } }
    /// `at`: a page just opened, with the highlight on that row (below 0 = its first).
    fn load(&self, a: &Rc<App>, at: Option<i32>) {
        let asked = self.asked.get() + 1;
        self.asked.set(asked);
        let path = self.path.borrow().clone();
        a.job(move |e| -> imd_core::Result<Known> {
            let (servers, playlists) = e.providers.in_order()?.into_iter().partition(|p| p.r#type.media_server());
            let mut k = Known { playlists, servers, follows: client::follow_state(&e.db)?, followers: master::followers(&e.db)?, ..Default::default() };
            let Some(p) = e.providers.active()? else { return Ok(k) };
            let of = |k: &mut Known, kind: Kind| -> imd_core::Result<()> {
                let table = match kind { Kind::Live => "channel", Kind::Movie => "movie", Kind::Series => "series" };
                let n: HashMap<i64, i64> = e.db.read(|c| imd_core::db::all(c, &format!("SELECT categoryId, count(*) FROM {table} WHERE providerId = ? AND categoryId IS NOT NULL GROUP BY categoryId"), [p], |r| Ok((r.get(0)?, r.get(1)?))))?.into_iter().collect();
                k.categories = lists::categories(&e.db, p, kind)?.into_iter().map(|c| { let n = n.get(&c.id).copied().unwrap_or(0); (c, n) }).collect();
                Ok(())
            };
            match path.rsplit('/').next().unwrap_or("") {
                "Playlists" => k.counts = e.db.read(|c| imd_core::db::all(c, "SELECT providerId, count(*) FROM channel GROUP BY providerId", [], |r| Ok((r.get(0)?, r.get(1)?))))?.into_iter().collect(),
                "TV Guide (EPG)" => { k.countries = edit::country_counts(&e.db, p)?; for x in &k.playlists { k.sources.extend(e.db.epg_sources(x.id)?.into_iter().map(|s| (x.id, s))); } }
                "EPG Sources" => for x in &k.playlists { k.sources.extend(e.db.epg_sources(x.id)?.into_iter().map(|s| (x.id, s))); },
                "Languages & Countries" => k.countries = edit::country_counts(&e.db, p)?,
                "Categories" | "Your Categories" => k.groups = lists::groups(&e.db, p, &e.settings())?,
                "Live" | "Manage Channels" => of(&mut k, Kind::Live)?,
                "Movies" => of(&mut k, Kind::Movie)?,
                "Series" => of(&mut k, Kind::Series)?,
                "Open-Source Logos" => { let s = e.settings(); k.folders = e.logos.folders(&e.db, s.logo_countries.as_deref())?; k.logos = e.logos.counts(); }
                "Channel Logos" => k.packed = LogoPacks::count(&e.db, p)?,
                "Channel Name Clean-Up" => k.names = e.db.read(|c| imd_core::db::all(c, "SELECT DISTINCT name FROM channel WHERE providerId = ? ORDER BY sortOrder LIMIT 5000", [p], |r| r.get(0)))?,
                "Category Name Clean-Up" => k.names = e.db.read(|c| imd_core::db::all(c, "SELECT DISTINCT name FROM category WHERE providerId = ? ORDER BY sortOrder", [p], |r| r.get(0)))?,
                _ => {}
            }
            Ok(k)
        }, move |a, r| {
            let p = &a.pages;
            if p.asked.get() != asked { return; }
            match r { Ok(k) => *p.known.borrow_mut() = k, Err(e) => return a.say(e.to_string()) }
            let rows = p.rows(a);
            let Some(at) = at else { return p.form.update(rows) };
            let w = a.win();
            w.set_settings(p.form.show(rows));
            let at = if at >= 0 && at < p.form.len() { at } else { p.form.first() };
            w.set_settings_current(at);
            w.invoke_show_setting(at.max(0));
        });
    }

    fn rows(&self, a: &Rc<App>) -> Vec<Row> {
        let (s, k, path) = (a.settings(), self.known.borrow(), self.path.borrow().clone());
        let (first, rest) = path.split_once('/').unwrap_or((&path, ""));
        // Two sections have a page of the same name.
        match (first, rest.rsplit('/').next().unwrap_or("")) {
            ("Playlists & Servers", "") => vec![sub("Playlists", "Add, update and manage your playlists", k.playlists.len().to_string()), sub("Media Servers", "Plex, Jellyfin, Emby, Stremio and network folders", k.servers.len().to_string())],
            ("Playlists & Servers", "Playlists") => playlists(a, &k),
            ("Playlists & Servers", "Media Servers") => crate::servers::rows(&k.servers, &s),
            ("Playlists & Servers", kind) => crate::servers::page(a, &kind.replace('\u{2215}', "/"), &k.servers),
            ("Home", _) => home(&s, &k),
            ("Live TV", _) => live(&s),
            ("TV Guide (EPG)", "") => guide(&s, &k),
            ("TV Guide (EPG)", _) => sources(&s, &k),
            ("Movies & Series", "") => films(a, &s),
            ("Movies & Series", "Trakt") => crate::servers::trakt(a),
            ("Movies & Series", _) => tmdb(a, &s),
            ("Recording & Live Pause", _) => recording(&s, &k),
            ("Picture & Sound", "") => playback(a, &s),
            ("Picture & Sound", _) => subtitles(a, &s),
            ("Appearance", "") => vec![sub("App", "Theme, colours, date and time", ""), sub("Live TV", "Guide rows, header and titles", ""), sub("Movies & Series", "Rows and titles", "")],
            ("Appearance", "App") => appearance(&s),
            ("Appearance", "Live TV") => appearance_live(&s),
            ("Appearance", "Movies & Series") => vec![
                pick("Movies & Series Rows", "How many rows of posters the Movies and Series pages show at once; 2 rows uses smaller posters", &[(false, "1 row"), (true, "2 rows")], s.vod_two_rows, |s, v| s.vod_two_rows = v),
                one(&s, "Text Sizing", "Size of movie, series and episode titles", "vodTitleSize", &SIZES),
            ],
            ("Appearance", "Date and Time") => date_time(&s),
            ("Appearance", _) => top_menu(&s),
            ("Keyboard", _) => keyboard(&s),
            ("Parental Controls", _) => parental(&s),
            ("SportsHub", _) => sports(&s),
            ("App", _) => { let mut l = vec![
                header("General"),
                switch("Simple Mode", "Only what's needed to watch: hides SportsHub, Recordings, Multi-Watch and most settings and menus, and shows no update messages. Off brings everything back.", s.on("simpleMode"), |a, on| { a.change(|s| s.set("simpleMode", on)); a.pages.list(a); }),
                switch("Start on Boot", "Open the app when the computer starts", a.e.db.state("startOnBoot").ok().flatten().is_some(), |a, on| match crate::system::start_on_boot(on) {
                    Ok(()) => { if let Err(e) = a.e.db.set_state("startOnBoot", on.then_some("on")) { a.say(e.to_string()); } a.pages.refresh(a); }
                    Err(e) => { log::warn!("start on boot: {e}"); a.say("The computer didn't allow that"); }
                }),
                app_language(a), on(&s, "Show What's New", "Shows the list of changes once after an update", "whatsNewOn"), later("Check for Updates", "Looks for a new version when the app opens", ""),
                button("Clear Watch History", "Remove Recently Watched channels and Continue Watching, with resume points and watched ticks, for every playlist", "", |a| a.confirm("Clear watch history?", "Recently watched channels, and where every film and episode was left.", "Clear", |a| { a.alter(|x| x.clear_history()); a.say("Watch history cleared"); })),
            ];
                if s.on("simpleMode") { l.truncate(2); l.push(app_language(a)); }
                l
            }
            ("Backup & Sync", _) => boxes(&s, &k),
            ("About", _) => vec![
                header("Support"), button("Support IMD TV", "Free and open source. Buy me a coffee if you'd like", "ko-fi.com/majorleeevil", |a| crate::servers::open(a, "https://ko-fi.com/majorleeevil")),
                header("IMD TV"), button("Website", "News and help", "imd-tv.com", |a| crate::servers::open(a, "https://imd-tv.com")), button("Contact", "Questions and feedback", "support@imd-tv.com", |a| crate::servers::open(a, "mailto:support@imd-tv.com")), button("Licence", "Free and open source software. It comes with no warranty", "GPL-3.0", |_| ()),
                button("Version", "IMD TV for Linux, Windows and macOS", env!("CARGO_PKG_VERSION"), |_| ()),
                info("It uses mpv and FFmpeg to play, Slint for its screens, SQLite, and logos from the tv-logo project. IMD TV gives no channels: it plays the playlists you add."),
                info(format!("Your playlists, settings and log are in {}", crate::data_dir().display())),
            ],
            (_, page) => channels(a, page, &s, &k),
        }
    }
}

const SIZES: [(&str, &str); 3] = [("LARGE", "Large"), ("MEDIUM", "Medium"), ("SMALL", "Small")];
const FOUR_SIZES: [(&str, &str); 4] = [("SMALL", "Small"), ("MEDIUM", "Medium"), ("LARGE", "Large"), ("XLARGE", "X-Large")];

/// Opens the page called `title` within this one.
pub fn sub(title: &'static str, note: &str, value: impl Into<String>) -> Row { let v: String = value.into(); button(title, note, if v.is_empty() { "›".into() } else { format!("{v}  ›") }, move |a| a.pages.enter(a, title)) }
fn flag(title: &str, note: &str, on: bool, f: fn(&mut Settings, bool)) -> Row { switch(title, note, on, move |a, v| a.change(|s| f(s, v))) }
fn pick<T: Copy + PartialEq + 'static>(title: &str, note: &str, all: &[(T, &str)], now: T, f: fn(&mut Settings, T)) -> Row {
    let values: Vec<T> = all.iter().map(|x| x.0).collect();
    choice(title, note, all.iter().map(|x| x.1.to_string()).collect(), values.iter().position(|v| *v == now).unwrap_or(0), move |a, i| { let v = values[i]; a.change(|s| f(s, v)) })
}
pub fn numbers(title: &str, note: &str, all: Vec<(i64, String)>, now: i64, f: fn(&mut Settings, i64)) -> Row {
    let l: Vec<(i64, &str)> = all.iter().map(|x| (x.0, x.1.as_str())).collect();
    pick(title, note, &l, now, f)
}
/// The same for a setting read by its name in 1.5.
pub fn on(s: &Settings, title: &str, note: &str, key: &'static str) -> Row { switch(title, note, s.on(key), move |a, v| a.change(|s| s.set(key, v))) }
fn one(s: &Settings, title: &str, note: &str, key: &'static str, all: &[(&'static str, &str)]) -> Row {
    let values: Vec<&'static str> = all.iter().map(|x| x.0).collect();
    choice(title, note, all.iter().map(|x| x.1.to_string()).collect(), values.iter().position(|v| *v == s.word(key)).unwrap_or(0), move |a, i| { let v = values[i]; a.change(|s| s.set(key, v)) })
}

/// What a level of an order can be: any kind, one that is lower down changing places with it, or none, which ends the order there.
fn with_priority<T: Copy + PartialEq>(order: &[T], level: usize, to: Option<T>) -> Vec<T> {
    let mut l = order.to_vec();
    let Some(to) = to else { l.truncate(level); return l };
    match l.iter().position(|x| *x == to) {
        Some(i) if level < l.len() => l.swap(i, level),
        Some(_) => {}
        None if level < l.len() => l[level] = to,
        None => l.push(to),
    }
    l
}
/// 1.5's First to Fourth Priority; a level shows once the one above it is set.
fn priorities<T: Copy + PartialEq + 'static>(first: &str, order: &[T], all: &[(T, &str)], f: fn(&Rc<App>, Vec<T>)) -> Vec<Row> {
    (0..all.len().min(order.len() + 1)).map(|level| {
        // Not the kinds above it. The first can't be none: something has to be used.
        let mut offered: Vec<(Option<T>, String)> = all.iter().filter(|x| !order[..level].contains(&x.0)).map(|x| (Some(x.0), x.1.into())).collect();
        if level > 0 { offered.push((None, "None".into())); }
        let now = order.get(level).copied();
        let at = offered.iter().position(|x| x.0 == now).unwrap_or(0);
        let (order, values) = (order.to_vec(), offered.iter().map(|x| x.0).collect::<Vec<_>>());
        choice(["First Priority", "Second Priority", "Third Priority", "Fourth Priority"][level], if level == 0 { first } else { "Used when the ones above have none" }, offered.into_iter().map(|x| x.1).collect(), at, move |a, i| f(a, with_priority(&order, level, values[i])))
    }).collect()
}

fn home(s: &Settings, k: &Known) -> Vec<Row> {
    use imd_core::home::{ROWS, move_row, row_order};
    let mut l = vec![on(s, "Home Page", "Off: no Home tab, and the app opens on Live TV.", "homeOn")];
    if !s.on("homeOn") { return l; }
    let (order, hidden) = (row_order(&s.words("homeOrder")), s.words("homeHidden"));
    let name = |key: &str| ROWS.iter().find(|r| r.0 == key).map_or("", |r| r.1);
    for (i, key) in order.iter().copied().enumerate() {
        l.push(header(name(key)));
        l.push(switch("Show on Home", "Shown on Home when it has something in it", !hidden.iter().any(|h| h == key), move |a, on| a.change(|s| { let mut h = s.words("homeHidden"); h.retain(|x| x != key); if !on { h.push(key.into()); } s.set("homeHidden", h) })));
        l.push(choice("Position", format!("Row {} of {} on Home", i + 1, order.len()), order.iter().enumerate().map(|(n, k)| format!("{}  {}", n + 1, name(k))).collect(), i, move |a, to| a.change(|s| { let o: Vec<String> = move_row(&s.words("homeOrder"), key, to).into_iter().map(Into::into).collect(); s.set("homeOrder", o) })));
    }
    l.push(header("Multi-Watch"));
    l.push(switch("Show on Home", "Shown on Home when it has something in it", !hidden.iter().any(|h| h == "multiview"), |a, on| a.change(|s| { let mut h = s.words("homeHidden"); h.retain(|x| x != "multiview"); if !on { h.push("multiview".into()); } s.set("homeHidden", h) })));
    let now = s.word("homeChannels");
    let mut from: Vec<String> = vec!["".into(), "fav".into()];
    for n in k.groups.iter().map(|g| g.name.clone()).chain(Some(now.to_string())) { if !from.contains(&n) { from.push(n); } }
    let at = from.iter().position(|f| f == now).unwrap_or(0);
    l.push(header("Starting Soon · Tonight"));
    l.push(choice("Channels", "Where these two rows look for programmes", from.iter().map(|f| match f.as_str() { "" => "Favourites and Recent Channels".into(), "fav" => "Favourites".into(), n => n.to_string() }).collect(), at, move |a, i| { let v = from[i].clone(); a.change(|s| s.set("homeChannels", v)) }));
    l.push(header("Playing"));
    l.push(on(s, "Autoplay While Scrolling", "Preview the focused channel after a short pause; when off, press Enter or click to preview", "autoplayOnScroll"));
    l
}
fn live(s: &Settings) -> Vec<Row> {
    let mut l = vec![
        header("Playing"),
        on(s, "Autoplay While Scrolling", "Preview the focused channel after a short pause; when off, press Enter or click to preview", "autoplayOnScroll"),
        on(s, "OK Opens Full Screen", "One press of Enter or one click on a channel goes straight to full screen; when off, the first one previews", "okFullScreen"),
        flag("Catch-Up", "Watch past programmes on channels that offer it. Off hides the clock icons, Restart and past programmes", s.catch_up_on, |s, v| s.catch_up_on = v),
    ];
    if s.catch_up_on { l.push(on(s, "Ask to Watch from the Start", "Opening a catch-up channel in full screen asks: live, or the programme from its start", "askFromStart")); }
    l.extend([
        flag("Catch-Up Category", "Catch-up in the live category list (catch-up from the guide still works)", s.show_catch_up_category, |s, v| s.show_catch_up_category = v),
        on(s, "LIVE Tag on the Preview", "The red LIVE tag over the TV guide's preview picture", "showLiveBadge"),
        flag("Last Channel on Start", "Open the last live channel when the app starts", s.last_channel_on_start, |s, v| s.last_channel_on_start = v),
        flag("Start on First Favourite", "The app starts in Favourites instead of the last category", s.start_on_favourite, |s, v| s.start_on_favourite = v),
        header("TV Guide"),
        on(s, "Wrap Around the Channel List", "Up on the first channel goes to the last, and Down on the last goes to the first", "wrapChannelList"),
        on(s, "Switch Channel on Reminders", "When a programme you set a reminder for starts and you haven't answered, its channel opens by itself. Only while the app is open", "reminderSwitch"),
        numbers("Full Screen After", "Go full screen after this long without a key or a click in the TV guide", [0, 30, 60, 120, 300, 600, 1800].map(|n| (n, match n { 0 => "Off".into(), ..60 => format!("{n} s"), _ => format!("{} min", n / 60) })).to_vec(), s.num("guideTimeoutSec"), |s, v| s.set("guideTimeoutSec", v)),
    ]);
    l
}
fn recording(s: &Settings, k: &Known) -> Vec<Row> {
    use imd_core::{model::ProviderType, record::{EARLY, LATE, free_bytes, free_text}};
    let on_now = s.on("recordingOn");
    let minutes = |title, note, all: &[i64], key: &'static str| {
        let l = all.to_vec();
        choice(title, note, all.iter().map(|m| if *m == 0 { "On time".into() } else { format!("{m} min") }).collect(), all.iter().position(|m| *m == s.num(key)).unwrap_or(0), move |a, i| { let v = l[i]; a.change(|s| s.set(key, v)) })
    };
    let mut l = vec![header("Recording"), switch("Recording", "Record live channels from the guide (right-click a channel)", on_now, |a, on| {
        if !on { return a.confirm("Turn recording off?", "Scheduled recordings are cancelled and any recording now stops. Your recordings are kept.", "Turn Off", |a| { a.change(|s| s.set("recordingOn", false)); a.rec.act(a, |e| e.rec().turn_off()); }); }
        a.confirm("Before You Record", "Recording one channel while you watch another needs two connections from your provider. Xtream logins tell the app their limit; M3U playlists don't. An hour of HD takes about 2 GB. The app has to be open when a recording is due: a recording that comes while it is closed is missed.", "OK", |a| a.change(|s| s.set("recordingOn", true)));
    })];
    let to = crate::record::folder(s);
    if on_now {
        l.push(button("Save Recordings To", format!("{}. Recordings another IMD TV saves there are listed too", to.display()), "", |a| pick_folder(a, "recordDir", crate::record::folder(&a.settings()))));
        l.push(button("Free Space", "Where recordings are saved", free_text(free_bytes(&to)), |a| a.pages.refresh(a)));
        l.push(on(s, "Record Buttons in the Player", "Record and Stop Recording in the live player. Off hides only the buttons: recording from the guide and catch-up downloads still work.", "recordButtons"));
        l.push(button("Series and Keywords", "Records every new episode of a series, or every programme with your words in its title", "", |a| a.rec.rules(a)));
        for p in k.playlists.iter().filter(|p| p.r#type == ProviderType::Dispatcharr) {
            l.push(info(format!("{}: {}", p.name, if p.password.as_deref().is_some_and(|x| !x.trim().is_empty()) { "Ready: this server records this playlist's channels. Other playlists' channels record on this computer." } else { "Recordings of this playlist are made on this computer. Add an API key to record on the server" })));
        }
    }
    let lengths = [0, 15, 30, 60];
    l.extend([header("Live Pause"),
        choice("Live Pause and Rewind", "Keeps the channel you are watching on this computer (about 4 GB an hour in HD), so you can pause and go back. Works on MPEG-TS (.ts) and HLS (.m3u8) channels, from the next channel you open. Keeps less, or nothing, when the disk is nearly full.",
            lengths.iter().map(|m| if *m == 0 { "Off".into() } else { format!("{m} minutes") }).collect(), lengths.iter().position(|m| *m == s.num("timeshiftMinutes")).unwrap_or(0), move |a, i| a.change(|s| s.set("timeshiftMinutes", lengths[i]))),
        button("Save Live Pause To", format!("Where live pause keeps the channel: {}", crate::feed::folder(s).display()), "", |a| pick_folder(a, "liveDir", crate::feed::folder(&a.settings())))]);
    if on_now {
        l.extend([
            header("Timing"),
            minutes("Start Early", "Guide times drift: scheduled recordings start this much earlier", &EARLY, "startEarlyMin"), minutes("End Late", "…and end this much later", &LATE, "endLateMin"),
            on(s, "Keep the Computer Awake While Recording", "Stops the computer sleeping mid-recording; the screen may go dark", "keepAwake"),
            on(s, "Download One at a Time", "Films and episodes you save wait for each other instead of all downloading at once", "oneDownload"),
        ]);
    }
    l
}
/// Where recordings, or what live pause keeps, go from now on; those made stay where they are.
fn pick_folder(a: &Rc<App>, key: &'static str, now: std::path::PathBuf) {
    let d = rfd::FileDialog::new().set_directory(now.ancestors().find(|p| p.exists()).unwrap_or(std::path::Path::new("/")));
    let f = |a: &Rc<App>, p: std::path::PathBuf| a.change(|s| s.set(key, p.to_string_lossy()));
    #[cfg(target_os = "macos")] if let Some(p) = d.pick_folder() { f(a, p); }
    #[cfg(not(target_os = "macos"))] a.job(move |_| d.pick_folder(), move |a, p| if let Some(p) = p { f(a, p) });
}
fn films(a: &Rc<App>, s: &Settings) -> Vec<Row> {
    let note = |t: &'static str| if a.e.tmdb.has_key() { t } else { "Needs a TMDB key: Settings › Movies & Series › TMDB Ratings" };
    let auto = |title, t, key: &'static str, on| switch(title, note(t), on, move |a, v| { a.change(|s| s.set(key, v)); a.fill_library(true); });
    let mut l = vec![
        header("Tabs & Layout"),
        flag("Show Movies & Series Tabs", "Off hides both tabs, for live TV only. Playlists keep their movies and series", s.vod_tabs, |s, v| s.vod_tabs = v),
        pick("Sort By", "Order of movies and series in every category", &[(VodSort::Playlist, "Playlist"), (VodSort::Az, "Alphabetical"), (VodSort::Added, "Recently Added")], s.vod_sort, |s, v| s.vod_sort = v),
        flag("All as One List", "Movies and Series show everything in one grid under All, in the Sort By order, instead of a row per category", s.vod_all_one_list, |s, v| s.vod_all_one_list = v),
        flag("Remove Title Prefixes", "Hides tags such as “TOP -”, “NF -” or “UK:” at the start of movie and series titles", s.vod_tidy_titles, |s, v| s.vod_tidy_titles = v),
        flag("Continue Watching First", "Puts the Continue Watching row above Favourites", s.continue_first, |s, v| s.continue_first = v),
        flag("Wide Continue Watching Cards", "Shows Continue Watching as landscape pictures instead of posters", s.continue_wide, |s, v| s.continue_wide = v),
        flag("Episode on Continue Watching Cards", "Shows which episode is next and how many are left on each series", s.continue_episode, |s, v| s.continue_episode = v),
        header("Categories"),
        flag("Recently Added Category", "A category of the newest movies and series (by the date the playlist gives) after Continue Watching", s.vod_recently_added, |s, v| s.vod_recently_added = v),
        flag("Unwatched Favourites", "Adds a category with the favourites you haven’t finished. A series comes back when it gets new episodes.", s.vod_unwatched_favs, |s, v| s.vod_unwatched_favs = v),
        auto("Trending", "This week's most popular films and series on TMDB that your playlists have", "vodTrending", s.on("vodTrending")),
        auto("Automatic Library", "Sorts movies and series into Horror, Action, Comedy and more, using TMDB", "vodAutoLibrary", s.on("vodAutoLibrary")),
    ];
    if s.on("vodAutoLibrary") { l.push(on(s, "All Playlists", "The genres gather titles from every playlist in use", "vodAutoLibraryAll")); }
    l.extend([
        header("Playing"),
        flag("Auto-Play Next Episode", "When an episode ends, the next one starts", s.autoplay_next, |s, v| s.autoplay_next = v),
        on(s, "External Player", "Adds a ↗ button next to Play, and External Player to the menus, to open films, episodes and live channels in another video app. Where you left off isn't saved", "externalPlayer"),
    ]);
    if s.on("externalPlayer") { l.push(crate::outside::row(a)); }
    l.extend([
        header("TMDB & Trakt"),
        sub("TMDB Ratings", "Shows each movie's and series' TMDB score on its poster and page", if s.on("tmdbOn") { "On" } else { "Off" }),
        sub("Trakt", crate::servers::TRAKT, &a.e.trakt.account().unwrap_or_default()),
    ]);
    l
}
fn tmdb(a: &Rc<App>, s: &Settings) -> Vec<Row> {
    let mut l = vec![on(s, "TMDB Ratings", "Shows each movie's and series' TMDB score on its poster and page. Needs your own free TMDB key.", "tmdbOn")];
    if !s.on("tmdbOn") { return l; }
    a.more.check(a, false);
    const KEY: &str = "The API key or the API read access token from themoviedb.org › Settings › API (free account).";
    l.extend([
        on(s, "Cast & Title Logos", "Shows the main actors and the title's own logo on film and series pages.", "tmdbDetails"),
        on(s, "Score on Posters", "The TMDB score in the corner of each poster", "tmdbTag"),
        on(s, "Skip Intros and Recaps", "In playlists' series, from IntroDB's free community list. IntroDB is told which episode you play.", "introDb"),
        button("TMDB API Key", KEY, if a.e.tmdb.has_key() { "••••••" } else { "Not set" }, |a| a.prompt_secret("TMDB API Key", KEY, |a, k| {
            if let Err(e) = a.e.tmdb.set_key(&k) { return a.say(e.to_string()); }
            a.more.check(a, true);
            a.fill_library(true);
            a.vod.reload(a);
            a.pages.refresh(a);
        })),
        button("Key Status", "Enter checks again. This product uses the TMDB API but is not endorsed or certified by TMDB.", a.more.status(a), |a| { a.more.check(a, true); a.pages.refresh(a); }),
    ]);
    l
}

// --- Appearance ---

/// 1.5's list for Reset Appearance.
const LOOKS: [&str; 26] = ["theme", "themeLooks", "appFont", "themeColour", "themeDark", "guideRows", "headerSize", "previewFade", "multiLineGuide", "channelWidth", "markPlaying", "showNavHints", "playlistInPlayer", "playlistInGuide", "autoHideMenu", "playerClockMode", "epgTextSize", "logoSize", "customColours", "dateFormat",
    "topMenuOrder", "topMenuNames", "topMenuHidden", "topMenuStyle", "topMenuDim", "topMenuOpenOnHighlight"];

fn appearance(s: &Settings) -> Vec<Row> {
    let colours = look::COLOURS.map(|c| (c.0, c.1));
    let look_now = look::look(s);
    let mut l = vec![
        header("Theme"),
        choice("Theme", "How the whole app looks", look::THEMES.iter().map(|t| t.1.to_string()).collect(), look::THEMES.iter().position(|t| t.2 == look_now).unwrap_or(0), |a, i| a.change(|s| look::set_theme(s, look::THEMES[i].0))),
    ];
    if look::colourable(look_now) { l.push(one(s, "Theme Colour", &format!("Background colour of {}", look::theme_name(s)), "themeColour", &colours)); }
    if look::colourable(look_now) && s.word("themeColour") == "CUSTOM" {
        let now = look::custom(s);
        for (i, t) in ["Accent Colour", "Background Colour", "Text Colour", "Accent Text Colour"].into_iter().enumerate() {
            let shown = now[i].map(|c| format!("#{c:06X}"));
            let was = shown.clone().unwrap_or_default();
            l.push(button(t, "A hex colour such as #E5A00D. Leave it empty for the theme's own", shown.unwrap_or("Default".into()), move |a| a.prompt(t, "#E5A00D", &was, move |a, v| {
                let c = look::hex(&v);
                if c.is_none() && !v.is_empty() { return a.say("Enter six letters and digits, such as #E5A00D"); }
                a.change(|s| { let mut all = look::custom(s); all[i] = c; s.set("customColours", all.map(|c| c.map_or(String::new(), |c| format!("#{c:06X}"))).join(",")); });
            })));
        }
    }
    if look::colourable(look_now) || look_now == crate::Look::Q { l.push(choice("Theme Mode", "Dark uses near-black versions of the theme colour", vec!["Light".into(), "Dark".into()], s.on("themeDark") as usize, |a, i| a.change(|s| s.set("themeDark", i == 1)))); }
    if look_now != crate::Look::Teletext { l.push(one(s, "Font", "The lettering used across the app", "appFont", &[("", "The Theme’s Own"), ("DOSIS", "Dosis")])); }
    l.extend([
        header("Menu & Top Bar"),
        on(s, "Hide the Menu Until It's Used", "The menu fades away and comes back when you move onto it, like an auto-hiding taskbar", "autoHideMenu"),
        sub("Date and Time", "The clock and date at the top of the screen, and in the player", ""), sub("Top Menu", "Tabs, their order and names, and how the menu looks", ""),
        on(s, "Show Ping", "Connection time to Cloudflare (1.1.1.1) in the top bar, checked every 30 seconds", "showPing"),
        header("General"),
        on(s, "Navigation Hints", "The key hints in the TV guide and on Home", "showNavHints"),
        header("Category List"),
        flag("Channel Count in Categories", "The number of channels or titles beside each category name", s.show_category_counts, |s, v| s.show_category_counts = v),
        header("Reset"),
        button("Reset Appearance", "Theme, colours, guide layout and clock back to their defaults", "", |a| a.confirm("Reset Appearance?", "Puts every Appearance setting back to its default.", "Reset", |a| {
            a.change(|s| { let d = Settings::default(); s.reset(&LOOKS); (s.rail_docked, s.show_date_time, s.show_date, s.clock_24h, s.clock_12_colon) = (d.rail_docked, d.show_date_time, d.show_date, d.clock_24h, d.clock_12_colon); });
            a.say("Appearance settings reset to default");
        })),
    ]);
    l
}
fn appearance_live(s: &Settings) -> Vec<Row> {
    let l = look::look(s);
    let offered = look::rows_offered(l, s.word("headerSize"));
    let sizes = SIZES.map(|x| x.0);
    vec![
        header("Guide Layout"),
        numbers("Channels in Guide", "How many channel rows the guide shows at once; more rows are shorter with smaller text. A big window has room for more", offered.iter().map(|n| (*n, n.to_string())).collect(), s.num("guideRows").clamp(offered[0], offered[offered.len() - 1]), |s, v| s.set("guideRows", v)),
        choice("Header Size", "A smaller header makes the guide taller, with more channels", SIZES.map(|x| x.1.to_string()).to_vec(), sizes.iter().position(|x| *x == s.word("headerSize")).unwrap_or(0), move |a, i| a.change(|s| look::set_header(s, sizes[i]))),
        on(s, "Preview Fade", "Blend the preview into the background; off shows it as a framed box", "previewFade"),
        flag("Keep Categories on the Left", "Shows the category list beside the guide all the time, where the window is wide enough; Left from the first column moves into it", s.rail_docked, |s, v| s.rail_docked = v),
        on(s, "Channel Tiles", "Live TV shows big tiles beside the category list instead of the guide", "channelTiles"),
        on(s, "Multi-Line Names", "Let channel names and programme titles wrap onto 2 lines in the guide. This needs taller rows: few channels in the guide", "multiLineGuide"),
        header("Channel Names"),
        one(s, "Channel Name Width", "How much room the guide gives channel names; the programmes get the rest. Large and X-Large also show the channel name beside its logo at the top", "channelWidth", &FOUR_SIZES),
        on(s, "Mark the Playing Channel", "A ▶ before the name of the channel that is playing, so you can find it again after scrolling the guide", "markPlaying"),
        header("Playlist Name"),
        on(s, "Playlist Colours", "A coloured dot on each channel’s logo and by the playlist’s name, to tell playlists apart", "playlistColours"),
        on(s, "Playlist Name in the Guide", "Shows which playlist the guide is from, under the clock", "playlistInGuide"),
        on(s, "Playlist Name in the Player", "Shows which playlist the playing channel is from, above the channel name", "playlistInPlayer"),
        header("Player Info"),
        numbers("Info Bar Stays For", "How long the channel info stays on screen in full screen, after a key, the mouse or a channel change", [3, 5, 10, 15, 30].map(|n| (n, format!("{n} s"))).to_vec(), s.info_bar_sec, |s, v| s.info_bar_sec = v),
        on(s, "Stream Tags", "Shows the picture's size and rate, and the sound's kind, in the player", "playerTags"),
        on(s, "Programme Description", "Shows what the programme is about in the live player", "playerDescription"),
        header("Text"),
        one(s, "Text Sizing", "Size of channel names and programme titles", "titleSize", &SIZES),
        one(s, "Channel Logo Size", "Logo in the guide header. A Medium header shows each size a little smaller; a Small header stays at Medium. Small also makes the guide's logos smaller", "logoSize", &FOUR_SIZES),
        on(s, "Even Logo Sizes", "Makes square logos smaller, so they look about as big as wide ones.", "logoEven"),
        on(s, "Logos on the Left", "Lines channel logos up on the left instead of centring them.", "logoLeft"),
        one(s, "Text Size", "Size of all text in the TV guide", "epgTextSize", &FOUR_SIZES),
        numbers("Description Time to Scroll", "How long a long programme description waits before it scrolls", [5, 3, 2].map(|n| (n, format!("{n} s"))).to_vec(), s.num("descScrollSec"), |s, v| s.set("descScrollSec", v)),
    ]
}
fn date_time(s: &Settings) -> Vec<Row> {
    let mut l = vec![
        header("Clock"), flag("Clock", "The time at the top of the screen", s.show_date_time, |s, v| s.show_date_time = v), flag("Date", "The date beside the clock", s.show_date, |s, v| s.show_date = v),
        flag("24-Hour Clock", "13:05 instead of 1.05pm", s.clock_24h, |s, v| s.clock_24h = v),
    ];
    if !s.clock_24h { l.push(flag("Colon in Times", "On: 11:20pm. Off: 11.20pm", s.clock_12_colon, |s, v| s.clock_12_colon = v)); }
    let now = chrono::Local::now();
    let shown = ["DM", "MD", "DMY", "MDY", "D_MON", "MON_D", "D_MON_Y", "ISO", "FULL"].map(|f| (f, look::date(now, f)));
    l.extend([
        header("Date"), one(s, "Date Format", "How dates show next to the clock. Each choice shows today as an example", "dateFormat", &shown.each_ref().map(|x| (x.0, x.1.as_str()))),
        header("Full Screen"), one(s, "Clock in Player", "Show the time in the top-right corner of full screen", "playerClockMode", &[("OFF", "Off"), ("LIVE", "On (Live TV Only)"), ("ALL", "On (Universal)")]),
        on(s, "Recent Channels in Info Bar", "The recently watched channel cards in the info bar over full-screen live TV", "showOverlayRecents"),
    ]);
    l
}
fn top_menu(s: &Settings) -> Vec<Row> {
    let mut l = vec![
        header("Look"),
        one(s, "Style", "How each tab is drawn in the top menu", "topMenuStyle", &[("ICON_NAME", "Icon & Name"), ("NAME", "Name Only"), ("ICON", "Icon Only")]),
        one(s, "Dim Behind", "How much the picture behind the top menu is darkened", "topMenuDim", &[("LIGHT", "Light"), ("STRONG", "Strong")]),
        on(s, "Open Tabs on Highlight", "Resting on a tab with the arrow keys opens it, without pressing Enter. Search and Settings still need Enter", "topMenuOpenOnHighlight"),
    ];
    let order = look::order(s);
    let names: Vec<String> = order.iter().enumerate().map(|(i, &t)| format!("{}  {}", i + 1, look::tab_name(s, t))).collect();
    let hidden = s.words("topMenuHidden");
    for (at, &t) in order.iter().enumerate() {
        let (key, usual, _) = look::TABS[t];
        let (shown, o) = (look::tab_name(s, t), order.clone());
        l.push(header(shown.clone()));
        let was = if shown == usual { String::new() } else { shown.clone() };
        l.push(button("Rename", "Leave empty for the usual name", shown, move |a| a.prompt("Rename", usual, &was, move |a, v| a.change(|s| {
            let mut n = s.names("topMenuNames");
            let v: String = v.chars().take(24).collect();
            if v.is_empty() || v == usual { n.remove(key); } else { n.insert(key.into(), v.into()); }
            s.set("topMenuNames", n);
        }))));
        l.push(choice("Position", format!("Number {} of {} in the top menu", at + 1, order.len()), names.clone(), at, move |a, to| { let mut o = o.clone(); o.swap(at, to); a.change(|s| s.set("topMenuOrder", o.iter().map(|&i| look::TABS[i].0.to_string()).collect::<Vec<_>>())); }));
        if matches!(key, "HOME" | "SETTINGS") { l.push(info("Always shown, so the menu can't lock you out")); }
        else { l.push(switch("Show in Top Menu", "", !hidden.iter().any(|h| h == key), move |a, on| a.change(|s| { let mut h = s.words("topMenuHidden"); h.retain(|x| x != key); if !on { h.push(key.into()); } s.set("topMenuHidden", h); }))); }
    }
    l.extend([header("Reset"), button("Reset Top Menu", "The usual order, names and look", "", |a| a.change(|s| s.reset(&["topMenuOrder", "topMenuNames", "topMenuHidden", "topMenuStyle", "topMenuDim", "topMenuOpenOnHighlight"])))]);
    l
}

// --- Keyboard ---

const ARROW_ACTIONS: [(&str, &str); 11] = [("CHANNEL_PREV", "Previous Channel"), ("CHANNEL_NEXT", "Next Channel"), ("WATCHED_BACK", "Back Through Watched Channels"), ("WATCHED_FORWARD", "Forward Through Watched Channels"), ("CHANNEL_LIST", "Channel List"),
    ("GUIDE", "TV Guide"), ("CATEGORIES", "Categories"), ("INFO", "Info Overlay"), ("SETTINGS", "Settings"), ("MULTI_WATCH", "Add to Multi-Watch"), ("NOTHING", "Nothing")];
/// What an arrow does over full-screen live TV: 1.5's `dpadAction`. `key`: UP, DOWN, LEFT or RIGHT.
pub fn arrow(s: &Settings, key: &str) -> &'static str {
    let set = s.word("dpadKeys").split(',').filter_map(|p| p.split_once('=')).find(|p| p.0.trim() == key).map(|p| p.1.trim().to_string());
    if let Some(a) = set.as_deref().and_then(|v| ARROW_ACTIONS.iter().find(|a| a.0 == v)) { return a.0; }
    let first = matches!(key, "UP" | "LEFT");
    // The other pair goes through the channels watched; "CHANNEL" and "PREVIOUS" are how older versions kept these.
    let zaps = match set.as_deref() { Some("CHANNEL") => true, Some("PREVIOUS") => false, _ => matches!(key, "LEFT" | "RIGHT") == s.on("zapLeftRight") };
    match (zaps, first) { (true, true) => "CHANNEL_PREV", (true, false) => "CHANNEL_NEXT", (false, true) => "WATCHED_FORWARD", (false, false) => "WATCHED_BACK" }
}
fn keyboard(s: &Settings) -> Vec<Row> {
    let offered = ARROW_ACTIONS;
    let mut l = vec![header("Full Screen")];
    for (key, title) in [("UP", "Up While Watching"), ("DOWN", "Down While Watching"), ("LEFT", "Left While Watching"), ("RIGHT", "Right While Watching")] {
        let (now, values) = (arrow(s, key), offered.iter().map(|a| a.0).collect::<Vec<_>>());
        l.push(choice(title, "Full screen live TV: what this arrow does", offered.iter().map(|a| a.1.to_string()).collect(), values.iter().position(|v| *v == now).unwrap_or(values.len() - 1), move |a, i| {
            let v = values[i];
            a.change(|s| { let mut l: Vec<String> = s.word("dpadKeys").split(',').filter(|p| !p.is_empty() && p.split('=').next() != Some(key)).map(Into::into).collect(); l.push(format!("{key}={v}")); s.set("dpadKeys", l.join(",")); });
        }));
    }
    let back = if s.on("backToFullScreen") { 2 } else if s.on("backToCategories") { 1 } else { 0 };
    l.extend([
        on(s, "Back Goes to Last Channel", "In full screen Live TV, Esc flips between the last two channels. F or a double click leaves full screen", "backLastChannel"),
        header("TV Guide"),
        choice("Back in TV Guide", "What Esc does in the live TV guide while a channel is playing", ["Go to the Menu", "Go to the Categories", "Go to Full Screen"].map(String::from).to_vec(), back, |a, i| a.change(|s| { s.set("backToFullScreen", i == 2); s.set("backToCategories", i == 1); })),
        on(s, "Open Categories as You Move", "Moving onto a category with the arrow keys shows its channels in the guide straight away, without pressing Enter", "railOpenOnFocus"),
        header("Keys"),
        info("F or F11: full screen. G: the guide over the picture. S: stop. M: sound off. + and −: volume. Space: pause (live TV too, with Live Pause on; the comma and full stop rewind and fast-forward it). C: sound, subtitles and picture. 0 to 9: channel number."),
        info("Ctrl+1 to Ctrl+6: Live, Movies, Series, SportsHub, Search, Settings. Ctrl+F or /: search. Ctrl+Q: close the app. The menu key or a right click: what can be done to a channel, film or category."),
    ]);
    l
}

// --- Channels and categories ---

const LOGOS: [(LogoKind, &str); 4] = [(LogoKind::Playlist, "Playlist"), (LogoKind::OpenSource, "Open-Source Logos"), (LogoKind::Pack, "My Logo Pack"), (LogoKind::Epg, "EPG Logos")];
const GUIDES: [(GuideKind, &str); 3] = [(GuideKind::Playlist, "Playlist"), (GuideKind::User, "Your EPG Sources"), (GuideKind::OpenSource, "Open-Source Guide")];

/// Logos matched again, and their lists fetched, where open-source ones are used.
fn logos_again(a: &Rc<App>) {
    a.job(|e| { let s = e.settings(); if let Ok(Some(p)) = e.providers.active() && s.logo_order.contains(&LogoKind::OpenSource) && let Err(x) = e.logos.refresh(&e.db, p, s.logo_countries.as_deref()) { log::warn!("logos: {x}"); } }, |a, _| a.data_changed());
}
fn channels(a: &Rc<App>, page: &str, s: &Settings, k: &Known) -> Vec<Row> {
    if page.is_empty() { return vec![sub("Channels", "Logos, name clean-up and header channels", ""), sub("Categories", "Show, hide and reorder categories; languages; your own categories", "")]; }
    let Some(p) = k.active(a).cloned() else { return vec![info("Add a playlist first.")] };
    match page {
        "Channels" => {
            let short = |k: &LogoKind| match k { LogoKind::Playlist => "Playlist", LogoKind::OpenSource => "Open-source", LogoKind::Pack => "My Pack", LogoKind::Epg => "EPG" };
            let mut l = vec![
                header("Manage"), sub("Manage Channels", "Show and hide channels, by category", ""),
                header("Merging"), flag("Merge Channels", "Channels in a category that differ only by prefix / suffix, or Channel 1 instead of Channel One, and so on, show as a single channel.", s.merge_channels, |s, v| s.merge_channels = v),
            ];
            if s.merge_channels { l.push(sub("Merge Options", "Merge across, merge by and playlists", "")); }
            l.extend([
                header("Logos & Names"),
                sub("Channel Logos", "Where logos come from, in order; your logo pack", s.logo_order.iter().map(short).collect::<Vec<_>>().join(" → ")),
                sub("Channel Name Clean-Up", "Remove or rename prefixes and suffixes such as “UK|”", if p.name_strip.is_empty() { "None" } else { &p.name_strip }),
                flag("Remove Special Characters", "Remove small and circled letters and symbols such as “ᴿᴬᵂ”, “ⓋⒾⓅ” and “◉” from channel names", s.remove_name_symbols, |s, v| s.remove_name_symbols = v),
                flag("Capitalise Names", "Channel names written all in capitals show as “Sky Movies Action”; initials such as BBC, ITV and HD stay in capitals", s.capitalise_names, |s, v| s.capitalise_names = v),
                flag("Hide Header Channels", "Hide divider rows such as “#### CHANNEL ####”", s.hide_header_channels, |s, v| s.hide_header_channels = v),
                flag("Channel Numbers", "Show the number beside channel names", s.show_channel_numbers, |s, v| s.show_channel_numbers = v),
            ]);
            if s.show_channel_numbers { l.push(flag("Number from 1 in Each Category", "Counts channels by their place in the category instead of the playlist's numbers. The number keys follow it", s.number_per_category, |s, v| s.number_per_category = v)); }
            l.push(one(s, "Channel Display", "What the TV guide shows for each channel", "guideDisplay", &[("NAME", "Channel Name"), ("LOGO", "Logo Only"), ("BOTH", "Name + Logo")]));
            l
        }
        "Manage Channels" => {
            let strip = parse_strip_list(&p.category_strip);
            let mut l = vec![info("Pick a category to show or hide its channels. To move a channel, right-click it in the guide.")];
            l.extend(k.categories.iter().map(|(c, n)| { let id = c.id; button(shown_name(c, &strip), format!("{n} channels"), "›", move |a| channels_of(a, id)) }));
            l
        }
        "Merge Options" => vec![
            pick("Merge Across", "Merge only within each category, or also when the same channel is in different categories", &[(false, "Same Category"), (true, "Across Categories")], s.merge_across, |s, v| s.merge_across = v),
            pick("Merge by", "Which source a merged channel plays: the best resolution, or the one that answers quickest", &[(MergeBy::Resolution, "Resolution"), (MergeBy::Latency, "Latency")], s.merge_by, |s, v| s.merge_by = v),
            sub("Playlists", "Which playlists merge their channels", ""),
        ],
        "Playlists" => k.playlists.iter().map(|p| { let p = p.clone(); switch(p.name.clone(), "Merge this playlist's duplicate channels", p.merge_on, move |a, on| { let p = ProviderRow { merge_on: on, ..p.clone() }; a.alter(move |e| e.save_playlist(&p)) }) }).collect(),
        "Channel Logos" => {
            let mut l = priorities("Where logos come from first", &s.logo_order, &LOGOS, |a, o| { a.change(|s| s.logo_order = o); logos_again(a); });
            l.push(sub("Open-Source Logos", "On or off, and which countries they come from", if s.logo_order.contains(&LogoKind::OpenSource) { "On" } else { "Off" }));
            if s.logo_order.contains(&LogoKind::Pack) {
                l.push(header("My Logo Pack"));
                l.push(button("Browse Files…", "A .zip file of pictures named like your channels", "", |a| pick_file(a, "Logo pack", &["zip"], |a, f| {
                    a.job(move |e| { let p = e.providers.active()?.unwrap_or(0); e.packs.import(&e.db, p, &f) }, |a, r| { a.say(match r { Ok(r) => format!("{} logos read, {} channels matched", r.images, r.matched), Err(e) => e.to_string() }); a.data_changed(); });
                })));
                if k.packed > 0 { let id = p.id; l.push(button("Remove Logo Pack", format!("{} logos in use", k.packed), "", move |a| a.confirm("Remove your logo pack?", "Channels go back to their other logos.", "Remove", move |a| a.alter(move |e| e.packs.remove(&e.db, id))))); }
            }
            l
        }
        "Open-Source Logos" => {
            let used = s.logo_order.contains(&LogoKind::OpenSource);
            let mut l = vec![switch("Use Open-Source Logos", "Channel logos from the tv-logos collection. Each one is downloaded the first time it is shown", used, |a, on| {
                if !on && a.settings().logo_order.len() == 1 { return a.say("Pick another kind of logo under Channel Logos first"); }
                a.change(|s| { s.logo_order.retain(|k| *k != LogoKind::OpenSource); if on { s.logo_order.push(LogoKind::OpenSource); } });
                logos_again(a);
            })];
            if !used { return l; }
            let now: Vec<String> = k.folders.iter().map(|f| f.to_string()).collect();
            { let now = now.clone(); l.push(switch("Automatic", "The countries in your playlists and this computer's country", s.logo_countries.is_none(), move |a, on| { a.change(|s| s.logo_countries = (!on).then(|| now.clone())); logos_again(a); })); }
            for (f, _) in LOGO_FOLDERS {
                let (now, n) = (now.clone(), k.logos.get(*f));
                l.push(switch(folder_name(f), n.map_or("Not downloaded".into(), |n| format!("Logos: {n}")), k.folders.contains(f), move |a, on| { let mut l = now.clone(); l.retain(|x| x != f); if on { l.push(f.to_string()); } a.change(|s| s.logo_countries = Some(l)); logos_again(a); }));
            }
            l
        }
        "Channel Name Clean-Up" | "Category Name Clean-Up" => clean_up(p, k, page.starts_with("Category")),
        "Categories" => {
            let mut l = vec![
                header("Manage"), sub("Languages & Countries", "Show or hide every category of a language or country", ""), sub("Your Categories", "Create, rename and delete your own categories", k.groups.len().to_string()),
                sub("Category Name Clean-Up", "Remove or rename prefixes and suffixes in category names", if p.category_strip.is_empty() { "" } else { &p.category_strip }), sub("Manage Provider Categories", "Show and hide the playlist's categories", ""),
                header("Category List"),
                flag("Recently Watched", "Show the Recently Watched category in the TV guide", s.show_recent, |s, v| s.show_recent = v),
                flag("All Channels", "Adds a category with every channel of the categories you show (up to 5,000)", s.all_channels, |s, v| s.all_channels = v),
                flag("Categories A–Z", "The playlist's categories in the TV guide in alphabetical order. Your categories, Favourites and Recently Watched stay where they are", s.categories_az, |s, v| s.categories_az = v),
                flag("Other Playlists in the Category List", "On: every playlist is listed under the TV guide's categories. Off: only this playlist's categories", s.rail_other_playlists, |s, v| s.rail_other_playlists = v),
                flag("Your Categories in Every Playlist", "Your categories from every playlist show whichever playlist is in use, and can hold channels from several playlists. Favourites already do", s.global_groups, |s, v| s.global_groups = v),
            ];
            if s.rail_other_playlists { l.push(on(s, "Favourites and Your Categories First", "They stay above the playlists in the category list, also when a playlist is closed", "groupsAbovePlaylists")); }
            l.push(flag("Favourites per Playlist", "Favourites show only the favourites of the playlist in use, not those of every playlist", s.favourites_per_playlist, |s, v| s.favourites_per_playlist = v));
            if !s.on("autoGuide") { l.push(on(s, "Genres", "Adds All sports, All news, All kids and more to the list, each gathering the playlist's categories with that in the name", "genreGroups")); }
            l
        }
        "Languages & Countries" => languages(a, s, k),
        "Your Categories" => {
            let mut l = vec![button("Add Category", "Create a category of your own", "", |a| a.prompt("Add Category", "Name", "", |a, t| if !t.is_empty() { a.alter(move |e| { let p = e.providers.active()?.unwrap_or(0); edit::create_group(&e.db, p, &t).map(|_| ()) }) })), info("Add channels by right-clicking them in the guide. Move up and Move down there change their order.")];
            for g in &k.groups {
                let place = match g.placement { GroupPlacement::Top => "Top of the List", GroupPlacement::Normal => "Above Provider Categories", GroupPlacement::Bottom => "Below Provider Categories" };
                let (id, name) = (g.id, g.name.clone());
                l.push(button(name.clone(), place, "›", move |a| group(a, id, &name)));
            }
            l
        }
        "Manage Provider Categories" => vec![sub("Live", "Live TV categories", ""), sub("Movies", "Movie categories", ""), sub("Series", "Series categories", "")],
        _ => {
            let Some((kind, name)) = KINDS.into_iter().find(|x| x.1 == page) else { return vec![] };
            let (id, strip) = (p.id, parse_strip_list(&p.category_strip));
            let mut l = vec![
                button("Show All", format!("Show Every {name} Category"), "", move |a| a.alter(move |e| edit::hide_kind(&e.db, &[id], kind, false))), button("Hide All", format!("Hide Every {name} Category"), "", move |a| a.alter(move |e| edit::hide_kind(&e.db, &[id], kind, true))),
                info("To move a category, right-click it in the category list."),
            ];
            l.extend(k.categories.iter().map(|(c, n)| {
                let id = c.id;
                switch(shown_name(c, &strip), format!("{n} {}{}", match kind { Kind::Live => "channels", Kind::Movie => "movies", Kind::Series => "series" }, if c.parental_lock { " · Locked" } else { "" }), !c.hidden, move |a, on| a.alter(move |e| edit::hide_category(&e.db, id, !on)))
            }));
            l
        }
    }
}
fn shown_name(c: &CategoryRow, strip: &[String]) -> String { let n = category_name(&c.name, c.custom_name.as_deref(), strip); if n.is_empty() { "Uncategorised".into() } else { n } }
fn folder_name(f: &str) -> String {
    if LOGO_REGIONS.contains(&f) { return match f { "international" => "International", "caribbean" => "Caribbean", "world-africa" => "Africa (Other Countries)", "world-asia" => "Asia (Other Countries)", "world-europe" => "Europe (Other Countries)", "world-latin-america" => "Latin America (Other Countries)", _ => "Middle East" }.into(); }
    f.split('-').map(|w| { let mut c = w.chars(); c.next().map_or(String::new(), |x| x.to_uppercase().chain(c).collect()) }).collect::<Vec<String>>().join(" ")
}
fn group(a: &Rc<App>, id: i64, name: &str) {
    let (n, m) = (name.to_string(), name.to_string());
    let mut l = vec![
        button("Rename…", "", "", move |a| { a.close_dialog(); a.prompt("Rename", "Name", &n, move |a, t| if !t.is_empty() { a.alter(move |e| edit::rename_group(&e.db, id, &t)) }); }),
        button("Delete", "", "", move |a| { a.close_dialog(); a.confirm(&format!("Delete “{m}”?"), "Its channels stay in their own categories.", "Delete", move |a| a.alter(move |e| edit::delete_group(&e.db, id))); }),
    ];
    for (t, by) in [("Move Up", -1), ("Move Down", 1)] { l.push(button(t, "", "", move |a| a.alter(move |e| { let p = e.providers.active()?.unwrap_or(0); edit::move_group(&e.db, p, id, by, &e.settings()) }))); }
    for (t, at) in [("Top of the List", GroupPlacement::Top), ("Above Provider Categories", GroupPlacement::Normal), ("Below Provider Categories", GroupPlacement::Bottom)] { l.push(button(t, "Priority", "", move |a| { a.close_dialog(); a.alter(move |e| edit::place_group(&e.db, id, at)); })); }
    l.push(button("Close", "", "", |a| a.close_dialog()));
    a.ask(&format!("“{name}”"), l);
}
/// One saved list: plain words are left out, "find=replace" ones are changed.
fn clean_up(p: ProviderRow, k: &Known, category: bool) -> Vec<Row> {
    let now = if category { &p.category_strip } else { &p.name_strip };
    let part = |renames: bool| now.split(',').map(str::trim).filter(|x| !x.is_empty() && x.contains('=') == renames).collect::<Vec<_>>().join(", ");
    let mut l = vec![];
    for (t, note, renames) in [("Prefixes or Suffixes to Remove", "Comma-separated, e.g. UK|, US |, 4K:", false), ("Prefixes or Suffixes to Rename", "Comma-separated find=replace, e.g. 3840P=4K, RAW=", true)] {
        let (was, other, p) = (part(renames), part(!renames), p.clone());
        l.push(button(t, note, if was.is_empty() { "None".into() } else { was.clone() }, move |a| { let (p, other) = (p.clone(), other.clone()); a.prompt(t, note, &was, move |a, v| {
            let wrong = v.split(',').any(|x| !x.trim().is_empty() && x.contains('=') != renames);
            if wrong { return a.say(if renames { "Write each as find=replace" } else { "Leave out the ="}); }
            let all = [v, other.clone()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(", ");
            let p = if category { ProviderRow { category_strip: all, ..p.clone() } } else { ProviderRow { name_strip: all, ..p.clone() } };
            a.alter(move |e| e.save_playlist(&p));
        }) }));
    }
    let strip = parse_strip_list(now);
    let shown = |n: &str| if category { category_name(n, None, &strip) } else { display_name(n, None, &strip) };
    l.push(header("Preview"));
    let before = l.len();
    l.extend(k.names.iter().filter_map(|n| { let to = shown(n); (to != *n).then(|| info(format!("{n}  →  {to}"))) }).take(12));
    if l.len() == before { l.push(info(if category { "No category names change" } else { "No channel names change" })); }
    l
}
fn languages(a: &Rc<App>, s: &Settings, k: &Known) -> Vec<Row> {
    let Some(p) = a.active.get() else { return vec![] };
    let lang = a.e.language.clone();
    let matching = { let lang = lang.clone(); move |a: &Rc<App>, on: bool| { let lang = lang.clone(); a.alter(move |e| { e.change(|s| s.match_tv_language = on)?; edit::match_language(&e.db, p, &lang, on, true) }); } };
    let mut l = vec![switch("Match Desktop Language", format!("Show only {lang} categories and ones with no language; hide the rest"), s.match_tv_language, matching.clone())];
    if s.match_tv_language { l.push(button("Match Again Now", format!("Hides every category that isn't {lang} again"), "", move |a| matching(a, true))); }
    // Other is only listed to bring back what it hid, once it has no live channels.
    let mut by: Vec<(&str, Vec<&edit::CountryCount>)> = vec![];
    for c in &k.countries { let n = countries::language_of(c.country.as_deref()); match by.iter_mut().find(|x| x.0 == n) { Some(x) => x.1.push(c), None => by.push((n, vec![c])) } }
    for (name, of) in by {
        let shown = of.iter().filter(|c| !c.hidden).count();
        let (all, n): (Vec<Option<String>>, i64) = (of.iter().map(|c| c.country.clone()).collect(), of.iter().map(|c| c.channels).sum());
        let hide = shown == of.len();
        let label = if of.len() == 1 { countries::country_label(of[0].country.as_deref()) } else { name.to_string() };
        l.push(button(label, format!("{n} channels"), if hide { "Shown" } else if shown == 0 { "Hidden" } else { "Partly" }, move |a| { let all = all.clone(); a.alter(move |e| edit::hide_countries(&e.db, p, &all.iter().map(|c| c.as_deref()).collect::<Vec<_>>(), hide)); }));
        if of.len() > 1 { for c in of { let country = c.country.clone(); l.push(switch(format!("      {}", countries::country_label(c.country.as_deref())), "", !c.hidden, move |a, on| { let c = country.clone(); a.alter(move |e| edit::hide_countries(&e.db, p, &[c.as_deref()], !on)); })); } }
    }
    l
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
    let s = a.settings();
    let mut l = vec![
        header("Add & Update"), button("Add Playlist", "Add another Xtream, M3U, Dispatcharr or Stalker playlist", "", |a| form(a, None)),
        numbers("Update Playlists Every", "How often every playlist downloads again in the background", UPDATE_HOURS.map(|h| (h, format!("{h} hours"))).to_vec(), s.playlist_update_hours, |s, v| s.playlist_update_hours = v),
        flag("Update on App Start", "Download every playlist each time the app opens", s.playlist_update_on_start, |s, v| s.playlist_update_on_start = v),
    ];
    if !k.playlists.is_empty() { l.push(button("Update Everything Now", "Playlists and guides", "", |a| a.update(true, false))); l.push(header("Your Playlists")); }
    if !a.e.keeps_logins { l.push(info("This computer has no place to keep passwords safely (a keyring), so playlists have to be signed in to again after the app closes.")); }
    if k.follows.is_some() { l.push(info("Playlists come from the TV box this app follows. Change them there.")); }
    for p in &k.playlists {
        let when = when_updated(a, p);
        let note = format!("{}, {} channels, {when}{}", type_name(p.r#type), k.counts.get(&p.id).copied().unwrap_or(0), if p.enabled { "" } else { ", switched off" });
        let id = p.id;
        l.push(button(p.name.clone(), note, if Some(p.id) == a.active.get() { "In use  ›" } else { "›" }, move |a| playlist(a, id)));
    }
    l
}
pub fn when_updated(a: &Rc<App>, p: &ProviderRow) -> String { p.last_sync.map_or("not loaded yet".into(), |t| updated_at(a, t)) }
pub fn updated_at(a: &Rc<App>, t: i64) -> String { format!("updated {} {}", day(t).to_lowercase(), crate::ui::clock(t, &a.settings())) }
/// Everything about one playlist.
fn playlist(a: &Rc<App>, id: i64) {
    a.job(move |e| Ok::<_, imd_core::Error>((e.db.provider(id)?, e.providers.in_order()?.iter().filter(|p| !p.r#type.media_server()).map(|p| p.id).collect::<Vec<_>>())), move |a, r| {
        let (p, order) = match r { Ok((Some(p), o)) => (p, o), Ok(_) => return, Err(e) => return a.say(e.to_string()) };
        if p.r#type != ProviderType::Xtream { a.ask(&p.name, playlist_rows(a, &p, &order, "")); return; }
        a.ask(&p.name, playlist_rows(a, &p, &order, LOOKING));
        ask_account(a, p, order);
    });
}
const LOOKING: &str = "Looking…";
/// The login's name, status, expiry and connections as the provider reports them, in the question on screen; Enter asks again.
fn ask_account(a: &Rc<App>, p: ProviderRow, order: Vec<i64>) {
    let Some(id) = a.dialog_id() else { return };
    a.dialog_rows(playlist_rows(a, &p, &order, LOOKING), Some(a.win().get_dialog_current()));
    let q = p.clone();
    a.job(move |e| e.providers.account(&q), move |a, r| if a.dialog_id() == Some(id) {
        let rows = playlist_rows(a, &p, &order, &account_text(p.username.as_deref(), r));
        a.dialog_rows(rows, Some(a.win().get_dialog_current()));
    });
}
fn account_text(user: Option<&str>, a: Option<Account>) -> String {
    let Some(a) = a else { return "The provider didn't answer. Enter tries again.".into() };
    let ends = a.exp_date.and_then(|t| t.parse::<i64>().ok()).filter(|t| *t > 0).and_then(|t| chrono::TimeZone::timestamp_opt(&chrono::Local, t, 0).single());
    [user.map(String::from), a.status, Some(ends.map_or("No expiry date".into(), |t| format!("Expires {}", crate::tr::date(&t, "%-d %b %Y")))),
        a.max_connections.filter(|n| *n > 0).map(|n| format!("{} of {n} connections in use", a.active_connections.unwrap_or(0)))].into_iter().flatten().collect::<Vec<_>>().join("  ·  ")
}
fn playlist_rows(a: &Rc<App>, p: &ProviderRow, order: &[i64], account: &str) -> Vec<Row> {
    let id = p.id;
    let again = move |a: &Rc<App>, f: Box<dyn FnOnce(&crate::engine::Engine) -> imd_core::Result<()> + Send>| { a.close_dialogs(); a.job(move |e| f(e), move |a, r| { if let Err(e) = r { a.say(e.to_string()); } a.data_changed(); playlist(a, id); }); };
    let save = move |a: &Rc<App>, p: ProviderRow| again(a, Box::new(move |e| e.save_playlist(&p)));
    let mut l = vec![];
    if Some(id) != a.active.get() && p.enabled { l.push(button("Use This Playlist", "Its channels open first", "", move |a| again(a, Box::new(move |e| e.providers.set_active(id))))); }
    if p.r#type == ProviderType::Xtream {
        let (p, order) = (p.clone(), order.to_vec());
        l.push(button("Account", account, "", move |a| ask_account(a, p.clone(), order.clone())));
    }
    l.push(button("Update Playlist Now", "", "", move |a| { a.close_dialogs(); load(a, id); }));
    { let p = p.clone(); l.push(button("Edit…", "Address, login and name", "", move |a| { a.close_dialogs(); form(a, Some(p.clone())); })); }
    { let q = p.clone(); l.push(switch("Switched On", "Off: kept, but not shown or updated", p.enabled, move |a, on| save(a, ProviderRow { enabled: on, ..q.clone() }))); }
    for (k, t) in [(Kind::Live, "Live TV"), (Kind::Movie, "Movies"), (Kind::Series, "Series")] {
        let q = p.clone();
        l.push(switch(t, format!("Load {t} from This Playlist"), p.loads(k), move |a, on| {
            let last = Kind::ALL.iter().filter(|x| q.loads(**x)).count() == 1;
            if !on && last { return a.say("A playlist has to load something"); }
            if !on { return again(a, Box::new(move |e| e.providers.stop_loading(id, k))); }
            let off = q.content_off.split(',').filter(|x| !x.is_empty() && *x != k.name()).collect::<Vec<_>>().join(",");
            save(a, ProviderRow { content_off: off, last_sync: None, ..q.clone() });
            a.say("Update the playlist to load it");
        }));
    }
    { let q = p.clone(); let steps: Vec<i64> = status::offset_steps().collect(); let at = steps.iter().position(|s| *s == p.catch_up_offset_minutes).unwrap_or(steps.len() / 2);
      l.push(choice("Catch-Up Time Offset", "For catch-up that plays the wrong part of a programme", steps.iter().map(|m| status::format_offset(*m)).collect(), at, move |a, i| save(a, ProviderRow { catch_up_offset_minutes: steps[i], ..q.clone() }))); }
    if order.len() > 1 { for (t, by) in [("Move Up", -1i64), ("Move Down", 1)] { let o = order.to_vec(); l.push(button(t, "In the list of playlists", "", move |a| { let mut o = o.clone(); let i = o.iter().position(|x| *x == id).unwrap_or(0) as i64; let j = (i + by).clamp(0, o.len() as i64 - 1); o.swap(i as usize, j as usize); again(a, Box::new(move |e| e.providers.set_order(&o))); })); } }
    { let n = p.name.clone(); l.push(button("Delete Playlist", "Remove this playlist from the app", "", move |a| { a.close_dialogs(); a.confirm(&format!("Delete {n}?"), "Its channels, favourites, your categories and guide links are removed.", "Delete", move |a| { a.play.left(a); a.alter(move |e| e.remove(id)); }); })); }
    l.push(button("Close", "", "", |a| a.close_dialogs()));
    l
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
        for (k, t) in [(Kind::Live, "Live TV"), (Kind::Movie, "Movies"), (Kind::Series, "Series")] {
            let g = f.clone();
            l.push(switch(t, format!("Load {t} from This Playlist"), !f.off.borrow().contains(&k), move |a, on| {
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
pub fn load(a: &Rc<App>, id: i64) {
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
                if new && watched { a.go(a.base()); }
                a.say("The playlist is ready. Its guide is loading.");
                a.job(move |e| e.load_guide(id, &App::busy), |a, _| { a.win().set_busy(Default::default()); a.data_changed(); });
            }
        }
    });
}
// Kept on this thread: what was typed isn't sent about.
thread_local! { static FAILED: RefCell<Option<Rc<dyn Fn(&Rc<App>, &str)>>> = const { RefCell::new(None) }; }
pub fn sentence(t: &str) -> String { let mut c = t.chars(); c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect::<String>() + "…") }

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

/// Channels matched to their guides again; `fetch`: guides that weren't used before are downloaded first.
fn guides_again(a: &Rc<App>, fetch: bool) {
    a.job(move |e| {
        if fetch { return e.update_guides(&App::busy); }
        let s = e.settings();
        for p in e.providers.in_order()? { matcher::rematch(&e.db, p.id, &s)?; }
        Ok::<_, imd_core::Error>(())
    }, |a, r| { a.win().set_busy(Default::default()); if let Err(e) = r { a.say(e.to_string()); } a.data_changed(); });
}
fn guide(s: &Settings, k: &Known) -> Vec<Row> {
    let mut l = vec![header("Sources"), sub("EPG Sources", "Add, rename, time-shift or remove guide sources", k.sources.len().to_string())];
    l.extend(priorities("Where guides come from first", &s.guide_kinds, &GUIDES, |a, o| {
        let new = o.iter().any(|k| !a.settings().guide_kinds.contains(k));
        a.change(|s| s.guide_kinds = o);
        guides_again(a, new);
    }));
    if s.guide_kinds.contains(&GuideKind::OpenSource) { l.push(switch("Open-Source Guides for Every Playlist", "On: every playlist you use gets open-source guides, so updates take longer. Off: only the playlist in use.", s.open_guides_all, |a, on| { a.change(|s| s.open_guides_all = on); if on { guides_again(a, true); } })); }
    l.extend([
        header("Missing Guides"),
        switch("Borrow Guide from Similar Channels", "A channel with no guide uses one with the same name, e.g. Sport HEVC uses Sport", s.borrow_sibling_guide, |a, on| { a.change(|s| s.borrow_sibling_guide = on); guides_again(a, false); }),
        on(s, "Event Channels: Name as Guide", "Channels with no guide whose name looks like an event (it has \"vs\", \"PPV\", \"Event\" or a time, e.g. \"ESPN+ 07: Duke vs UNC 7:00 PM\") show that name as the programme", "nameGuideAuto"),
        header("Categories"),
        on(s, "Automatic Guide", "Sorts every channel into sports, movies, news, kids and more by its name and guide, above your provider's own categories", "autoGuide"),
    ]);
    if s.on("autoGuide") {
        let mut of: Vec<(String, String)> = k.countries.iter().filter(|c| c.channels > 0).filter_map(|c| Some((c.country.clone()?, countries::country_label(c.country.as_deref())))).collect();
        of.sort_by(|a, b| a.1.cmp(&b.1));
        of.insert(0, (String::new(), "All Countries".into()));
        let at = of.iter().position(|c| c.0 == s.word("autoGuideCountry")).unwrap_or(0);
        l.push(choice("Country", "Only this country's channels in the automatic guide", of.iter().map(|c| c.1.clone()).collect(), at, move |a, i| { let c = of[i].0.clone(); a.change(|s| s.set("autoGuideCountry", c)); }));
    }
    let hours = UPDATE_HOURS.map(|h| (h, format!("{h} hours"))).to_vec();
    l.extend([
        header("Updates"),
        button("Update Now", "Download the TV Guide Now", "", |a| guides_again(a, true)),
        numbers("Update Every", "How often the guide downloads in the background", hours, s.epg_update_interval_hours, |s, v| s.epg_update_interval_hours = v),
        flag("Update on App Start", "Download the guide each time the app opens", s.epg_update_on_start, |s, v| s.epg_update_on_start = v),
        flag("Update When the Playlist Changes", "Download the guide after a playlist update", s.epg_update_on_playlist_change, |s, v| s.epg_update_on_playlist_change = v),
        header("Storage"),
        numbers("Upcoming Days to Keep", "Days of upcoming programmes stored at each update", (1..=14).map(|d| (d, d.to_string())).collect(), s.epg_days_to_keep, |s, v| s.epg_days_to_keep = v),
        numbers("Past Days to Keep", "Days of past programmes stored at each update", (0..=7).map(|d| (d, d.to_string())).collect(), s.epg_past_days, |s, v| s.epg_past_days = v),
        button("Clear Guide Data", "Remove downloaded programmes and automatic channel links", "", |a| a.confirm("Clear guide data?", "The guide stays empty until the next update.", "Clear", |a| a.alter(|e| status::clear_guide(&e.db)))),
    ]);
    l
}
fn sources(s: &Settings, k: &Known) -> Vec<Row> {
    let mut l = vec![];
    if k.playlists.is_empty() { l.push(info("Add a playlist first.")); }
    for p in &k.playlists {
        let id = p.id;
        if k.playlists.len() > 1 { l.push(header(p.name.clone())); }
        l.push(button("Add Source", "Type or paste an XMLTV guide URL", "", move |a| a.prompt("Add Source", "http://…/guide.xml.gz", "", move |a, t| {
            if !url::Url::parse(&t).is_ok_and(|u| matches!(u.scheme(), "http" | "https")) { return a.say("Enter the full address, starting with http:// or https://"); }
            a.alter(move |e| e.providers.add_epg_source(id, &t, None).map(|_| ()));
            a.say("Added. Update the guide to read it");
        })));
        l.extend(k.sources.iter().filter(|x| x.0 == id).map(|x| source(s, &x.1)));
    }
    l
}
fn source(s: &Settings, g: &EpgSourceRow) -> Row {
    let (id, name, minutes, open, off) = (g.id, guide_name(g), g.offset_minutes, g.origin == ORIGIN_EPGSHARE, s.guides_off.contains(&g.url));
    let (url, own) = (g.url.clone(), g.name.clone().unwrap_or_default());
    let mut value = if off { "Off".into() } else if minutes == 0 { String::new() } else { status::format_offset(minutes) };
    value.push_str(if value.is_empty() { "›" } else { "  ›" });
    button(name.clone(), format!("{}{}", if open { "Open-source. " } else { "" }, g.last_status.clone().unwrap_or("Not updated yet".into())), value, move |a| {
        let steps: Vec<i64> = status::offset_steps().collect();
        let at = steps.iter().position(|m| *m == minutes).unwrap_or(steps.len() / 2);
        let mut l = vec![choice("Time Offset", "Moves every programme of this guide", steps.iter().map(|m| status::format_offset(*m)).collect(), at, move |a, i| { let m = steps[i]; a.close_dialogs(); a.alter(move |e| e.db.tx(|c| c.execute("UPDATE epg_source SET offsetMinutes = ? WHERE id = ?", (m, id)).map(|_| ()))); })];
        if open { let url = url.clone(); l.push(switch(format!("Use {name}"), "Off keeps it in the list but never downloads or uses it", !off, move |a, on| { a.close_dialogs(); let url = url.clone(); a.change(|s| { s.guides_off.retain(|u| *u != url); if !on { s.guides_off.push(url); } }); guides_again(a, false); })); }
        else {
            let own = own.clone();
            l.push(button("Rename", "Leave empty for the address", "", move |a| { a.close_dialogs(); a.prompt("Rename", "Name", &own, move |a, t| a.alter(move |e| e.db.tx(|c| c.execute("UPDATE epg_source SET name = ? WHERE id = ?", (Some(t).filter(|t| !t.is_empty()), id)).map(|_| ())))); }));
            l.push(button("Remove Source", "Its guide goes too", "", move |a| { a.close_dialogs(); a.alter(move |e| e.providers.remove_epg_source(id)); }));
        }
        l.push(button("Close", "", "", |a| a.close_dialog()));
        a.ask(&name, l);
    })
}
/// Never its address: that can hold the login.
fn guide_name(g: &EpgSourceRow) -> String { g.name.clone().or_else(|| url::Url::parse(&g.url).ok().and_then(|u| u.host_str().map(Into::into))).unwrap_or("Guide".into()) }

/// A language, or `none`.
fn language(title: &str, note: &str, none: String, now: &Option<String>, f: fn(&mut Settings, Option<String>)) -> Row {
    let at = now.as_ref().and_then(|n| LANGUAGES.iter().position(|l| l.0 == n)).map_or(0, |i| i + 1);
    choice(title, note, std::iter::once(none).chain(LANGUAGES.iter().map(|l| l.2.to_string())).collect(), at, move |a, i| { let v = i.checked_sub(1).map(|i| LANGUAGES[i].0.to_string()); a.change(|s| f(s, v)); })
}
/// The words of the app: each computer's own, so it isn't among the settings that sync.
fn app_language(a: &Rc<App>) -> Row {
    let now = a.e.db.state("language").ok().flatten().and_then(|c| crate::tr::LANGS.iter().position(|l| l.0 == c)).map_or(0, |i| i + 1);
    choice("Language", "The app's language; System Default follows the computer. Texts without a translation stay in English.", std::iter::once("System Default".into()).chain(crate::tr::LANGS.iter().map(|l| l.1.to_string())).collect(), now, |a, i| {
        if let Err(e) = a.e.db.set_state("language", i.checked_sub(1).map(|i| crate::tr::LANGS[i].0)) { return a.say(e.to_string()); }
        a.speak();
        a.minute();
        a.pages.reread(a);
        a.play.options(a);
        a.play.draw(a);
        a.data_changed();
    })
}
fn playback(_: &Rc<App>, s: &Settings) -> Vec<Row> {
    let seconds = |l: &[i64]| l.iter().map(|&n| (n, if n == 0 { "Default".into() } else { format!("{n} s") })).collect::<Vec<_>>();
    vec![
        header("Picture"),
        pick("Picture Shape", "Also in the player, under Sound and subtitles", &[(VideoAspect::Auto, "Auto"), (VideoAspect::Wide, "16:9"), (VideoAspect::Standard, "4:3"), (VideoAspect::Fill, "Fill")], s.video_aspect, |s, v| s.video_aspect = v),
        header("Sound"),
        numbers("Audio Sync", "Moves the sound earlier (−) or later (+) to match the picture", (-20..=20).map(|n| (n * 50, if n > 0 { format!("+{} ms", n * 50) } else { format!("{} ms", n * 50) })).collect(), s.audio_delay_ms, |s, v| s.audio_delay_ms = v),
        language("Movies & Series Audio Language", "Plays this language when the film or episode has it", "The File’s Own".into(), &s.vod_audio_language, |s, v| s.vod_audio_language = v),
        header("Playback"),
        numbers("Buffer Before Playing", "How much of the stream to load before it plays, and again after it stalls. More means fewer stalls but a slower start. Applies from the next channel or title you start.", seconds(&[0, 5, 10, 15, 30]), s.buffer_seconds, |s, v| s.buffer_seconds = v),
        numbers("Skip Forward", "How far Right jumps in movies, series and catch-up. Default: 15 s.", seconds(&[0, 10, 15, 30, 60]), s.skip_forward_s, |s, v| s.skip_forward_s = v),
        numbers("Skip Back", "How far Left jumps back in movies, series and catch-up. Default: 5 s.", seconds(&[0, 5, 10, 15, 30]), s.skip_back_s, |s, v| s.skip_back_s = v),
        on(s, "Left and Right Skip", "In movies, series and catch-up, Left and Right skip straight away while the controls are hidden. Off: they show the controls first. Enter always shows them.", "arrowsSkip"),
        sub("Subtitles", "Movies & series and live TV", ""),
    ]
}
fn subtitles(a: &Rc<App>, s: &Settings) -> Vec<Row> {
    let mut l = vec![flag("Movies & Series", "Subtitles for movies and series that have them", s.subtitles_on, |s, v| s.subtitles_on = v)];
    if s.subtitles_on || s.live_subtitles_on { l.push(language("Subtitle Language", "Subtitles show only when there are some in this language", format!("This Computer's ({})", a.e.language), &s.subtitle_language, |s, v| s.subtitle_language = v)); }
    l.extend([
        flag("Live TV", "Show live channels' subtitles (in the subtitle language) when the stream has them", s.live_subtitles_on, |s, v| s.live_subtitles_on = v),
        flag("Subtitle Background", "The dark box behind subtitles. Off shows white text with a black outline", s.subtitle_background, |s, v| s.subtitle_background = v),
        one(s, "Online Subtitles", "Movies and series also look for subtitles on this site with your own API key; they appear in the player's subtitle choices", "onlineSubs", &imd_core::online_subs::SITES),
    ]);
    if s.word("onlineSubs") != "OFF" {
        const KEY: &str = "From your account on the subtitle site. Kept on this computer only, not in backups";
        l.push(button("API Key", KEY, if a.e.db.secret("onlineSubs").is_some() { "••••••" } else { "Not set" }, |a| a.prompt_secret("API Key", KEY, |a, k| { if let Err(e) = a.e.db.set_secret("onlineSubs", k.trim()) { a.say(e.to_string()); } a.pages.refresh(a); })));
    }
    l
}
fn parental(s: &Settings) -> Vec<Row> {
    let set = |title: &'static str, hint: &'static str, word: bool| move |a: &Rc<App>| a.prompt_secret(title, hint, move |a, t| {
        let ok = if word { t.trim().chars().count() >= 4 } else { (4..=8).contains(&t.len()) && t.chars().all(|c| c.is_ascii_digit()) };
        if !ok { return a.say(if word { "Use at least 4 letters" } else { "Use 4 to 8 digits" }); }
        match pin_hash(&t) { Err(e) => a.say(e.to_string()), Ok(h) => { a.change(|s| if word { s.parental_word = Some(h) } else { s.parental_pin = Some(h); s.parental_on = true }); a.say(if word { "Backup word set" } else { "PIN set" }); } }
    });
    if s.parental_pin.is_none() { return vec![info("A PIN keeps locked categories, channels and programmes from being watched without it. It is not a safe: someone who can use this computer's files can get round it."), { let f = set("Choose a PIN", "4 to 8 digits", false); switch("Parental Controls", "Ask for a PIN before rated content or a locked category plays", false, move |a, _| f(a)) }]; }
    // Everything here asks for the PIN: whoever can change it could switch it off.
    let guarded = |r: Row| r.guarded();
    vec![
        flag("Parental Controls", "Ask for a PIN before rated content or a locked category plays", s.parental_on, |s, v| s.parental_on = v),
        header("What's Locked"),
        pick("Lock Content Rated", "This rating and above needs the PIN", &[(AgeLimit::Pg, "PG and Up"), (AgeLimit::A12, "12A and up"), (AgeLimit::A15, "15 and up"), (AgeLimit::A18, "18 only")], s.age_limit, |s, v| s.age_limit = v),
        pick("Ask for the PIN", "How long an unlock lasts", &[(UnlockFor::App, "Until the App Closes"), (UnlockFor::EveryTime, "Every Time"), (UnlockFor::Programme, "Per Programme")], s.unlock_for, |s, v| s.unlock_for = v),
        flag("Lock Content with No Rating", "Programmes the guide gives no age rating need the PIN too.", s.lock_unrated, |s, v| s.lock_unrated = v),
        flag("Lock Settings", "Opening Settings needs the PIN, so nobody else can change them.", s.lock_settings, |s, v| s.lock_settings = v),
        header("PIN"),
        button("Change PIN", "", "", set("Choose a PIN", "4 to 8 digits", false)), button("Backup Word", "Unlocks if you forget the PIN", if s.parental_word.is_some() { "Set" } else { "Not Set" }, set("Choose a Backup Word", "At least 4 letters", true)),
    ].into_iter().map(guarded).chain([info("Lock a category or a channel from its menu: right-click it.")]).collect()
}

fn boxes(s: &Settings, k: &Known) -> Vec<Row> {
    let mut l = vec![header("Backup & Restore"), button("Restore", "A backup saved by IMD TV on a TV box", "›", |a| pick_file(a, "Backup", &["json", "backup", "txt"], restore_file))];
    l.push(later("Google Drive", "Backups and sync through your own Google Drive", ""));
    l.push(header("Sync"));
    match &k.follows {
        Some(f) => {
            let when = f.last_synced.map_or("Nothing copied yet".into(), |t| format!("Last copied {} {}", day(t).to_lowercase(), crate::ui::clock(t, s)));
            l.push(info(format!("This app follows {}. {when}.", f.name)));
            l.push(button("Sync Now", "Copy the box's playlists and settings now", "", |a| copy(a, true)));
            l.push(button("Forget Master", "Stop following this box", "", |a| a.confirm("Stop following?", "What was copied stays, and playlists can be changed here again.", "Stop following", |a| a.alter(|e| client::forget(&e.db)))));
        }
        None if k.followers.is_some() => {
            let list = k.followers.as_deref().unwrap_or_default();
            let some = !list.is_empty();
            l.push(switch("Master", "Other boxes copy this computer", true, move |a, _| if some { a.confirm("Stop being the master?", "Its followers keep what they copied, and have to be paired again to follow it later.", "Stop", |a| be_master(a, false)) } else { be_master(a, false) }));
            l.push(header("Followers"));
            for f in list {
                let (id, name) = (f.id.clone(), f.name.clone());
                let when = f.last_synced.map_or("Not synced yet".into(), |t| format!("Last synced {} {}", day(t).to_lowercase(), crate::ui::clock(t, s)));
                l.push(button(name.clone(), when, "Remove", move |a| { let id = id.clone(); a.confirm(&format!("Remove {name}?"), "It keeps what it copied, but no longer follows this computer.", "Remove", move |a| { let id = id.clone(); a.alter(move |e| master::remove(&e.db, &id)) }) }));
            }
            if !some { l.push(info("No followers yet. On the other box, set Role to Follower, then choose Master and pick this computer.")); }
            l.push(button("Set Up a Follower", "What to do on the other box", "", follower_steps));
        }
        None => {
            l.push(switch("Master", "TV boxes, iPhones and iPads on this network can copy this computer", false, |a, _| {
                a.ask("Before You Turn On Sync", vec![
                    info("• A follower becomes a copy of this computer: it takes its playlists, favourites, categories and settings. Playlists that aren't here are removed from it."),
                    info("• This computer must be on, with IMD TV open. A follower gets changes the next time it opens IMD TV, or within 6 hours."),
                    info("• Changes made on a follower are replaced at its next sync. What you watch is shared both ways."),
                    info("• Logins are sent only to boxes you pair, on this network."),
                    button("Turn On", "", "", |a| { a.close_dialog(); be_master(a, true); }), button("Cancel", "", "", |a| a.cancel_dialog()),
                ]);
            }));
            l.push(info("Copies playlists, favourites, categories and settings from an IMD TV box on this network. On the box, open Settings › Backup & Sync › Sync and set Role to Master."));
            l.push(button("Choose a Box", "Looks for masters on this network", "", find_boxes));
        }
    }
    l
}
fn follower_steps(a: &Rc<App>) {
    let port = a.master.borrow().as_ref().map_or(String::new(), |m| format!(" (port {})", m.port));
    a.ask("Set Up a Follower", vec![
        info("1. On the other box, open IMD TV › Settings › Backup & Sync › Sync."), info("2. Set Role to Follower, then choose Turn On and OK."), info("3. Still on the other box, choose Master, then pick this computer from the list."),
        info("4. A six-digit code appears here. Type it on the other box and choose Pair."), info(format!("This computer isn't in the list? Its firewall may be in the way: let IMD TV{port} through on your home network.")),
        button("OK", "", "", |a| a.close_dialog()),
    ]);
}
fn be_master(a: &Rc<App>, on: bool) { a.job(move |e| master::switch(&e.db, on), move |a, r| { if let Err(e) = r { return a.say(e.to_string()); } serve(a); a.pages.refresh(a); if on { follower_steps(a); } }); }
/// Starts or stops answering followers, as the settings have it.
pub fn serve(a: &Rc<App>) {
    let on = matches!(master::followers(&a.e.db), Ok(Some(_)));
    if !on { *a.master.borrow_mut() = None; return; }
    if a.master.borrow().is_some() { return; }
    let e = Arc::downgrade(&a.e);
    let copy = move |progress| { let e = e.upgrade().ok_or(imd_core::Error::Cancelled)?; imd_core::backup::export::snapshot(&e.providers, &e.settings(), progress) };
    let test = std::env::args().any(|a| a == "--test-secrets");
    match Master::start(a.e.db.clone(), copy, (!test).then(my_name).as_deref(), |e| crate::ui::post(move |a| told(a, e))) { Ok(m) => *a.master.borrow_mut() = Some(m), Err(e) => a.say(format!("Other boxes can't follow this computer: {e}")) }
}
/// The code on screen, over everything, until it is used, cancelled or expires.
fn told(a: &Rc<App>, e: master::Event) {
    thread_local! { static ASKED: Cell<Option<u64>> = const { Cell::new(None) }; }
    let close = |a: &Rc<App>| if let Some(id) = ASKED.take() { a.close_one(id); };
    match e {
        master::Event::Asked { name, code } => {
            close(a);
            let spaced = code.chars().map(String::from).collect::<Vec<_>>().join(" ");
            let no: Do = Rc::new(|a| { ASKED.set(None); if let Some(m) = &*a.master.borrow() { m.refuse(); } });
            let id = a.ask_with(&format!("Allow {name}?"), vec![info(format!("Type this code on {name} to let it copy this computer's playlists, logins and settings:")), crate::ui::code(spaced), button("Cancel", "", "", |a| a.cancel_dialog())], None, None, Some(no));
            ASKED.set(Some(id));
            slint::Timer::single_shot(master::CODE_FOR, move || if ASKED.get() == Some(id) && let Some(a) = crate::ui::app() { ASKED.set(None); a.close_one(id); });
        }
        master::Event::Answered { paired } => { close(a); a.say(if paired { "Paired" } else { "The wrong code was typed too often" }); a.pages.refresh(a); }
        master::Event::Synced { watched } => { if watched { a.data_changed(); } a.pages.refresh(a); }
    }
}
/// At the start, over the form for a first playlist.
pub fn damaged(a: &Rc<App>) {
    a.ask("Your playlists couldn't be read", vec![info("The file they were kept in is damaged. It was set aside, and the app starts again without it. A backup from a TV box brings playlists, favourites and settings back."),
        button("Restore a backup…", "", "", |a| { a.close_dialogs(); pick_file(a, "Backup", &["json", "backup", "txt"], restore_file); }), button("Start again", "", "", |a| a.close_dialog())]);
}
/// The system's own window; it waits on its own thread where the system allows that.
pub fn pick_file(a: &Rc<App>, what: &str, ends: &[&str], f: impl FnOnce(&Rc<App>, std::path::PathBuf) + Send + 'static) {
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
    #[test] fn a_login_says_what_it_is() {
        let a = |exp: Option<&str>, max| Some(Account { status: Some("Active".into()), max_connections: max, exp_date: exp.map(Into::into), ..Default::default() });
        assert_eq!(account_text(Some("jo"), a(Some("1800000000"), Some(2))), "jo  ·  Active  ·  Expires 15 Jan 2027  ·  0 of 2 connections in use");
        assert_eq!(account_text(None, a(Some("null"), Some(0))), "Active  ·  No expiry date");
        assert!(account_text(None, None).contains("tries again"));
    }
    #[test] fn an_order_changes_as_in_1_5() {
        let to = |l: &[i32], at, v| with_priority(l, at, v);
        assert_eq!((to(&[1, 2, 3], 0, Some(3)), to(&[1, 2], 1, Some(3)), to(&[1], 1, Some(2)), to(&[1, 2, 3], 1, None)), (vec![3, 2, 1], vec![1, 3], vec![1, 2], vec![1]));
    }
    #[test] fn arrows_do_what_1_5_s_do() {
        let with = |k: &str, zap: bool| { let mut s = Settings::default(); s.set("dpadKeys", k); s.set("zapLeftRight", zap); ["UP", "DOWN", "LEFT", "RIGHT"].map(|k| arrow(&s, k)) };
        assert_eq!(with("", false), ["CHANNEL_PREV", "CHANNEL_NEXT", "WATCHED_FORWARD", "WATCHED_BACK"]);
        assert_eq!(with("", true), ["WATCHED_FORWARD", "WATCHED_BACK", "CHANNEL_PREV", "CHANNEL_NEXT"]);
        assert_eq!(with("LEFT=GUIDE,UP=DEFAULT,DOWN=NEW,RIGHT=CHANNEL", false), ["CHANNEL_PREV", "CHANNEL_NEXT", "GUIDE", "CHANNEL_NEXT"]);
    }
    #[test] fn a_guide_is_never_called_by_its_address() {
        let g = EpgSourceRow { url: "http://h.example/xmltv.php?username=me&password=secret".into(), ..Default::default() };
        assert_eq!(guide_name(&g), "h.example");
        assert_eq!(guide_name(&EpgSourceRow { url: "secret".into(), ..Default::default() }), "Guide");
        assert_eq!(sentence("loading films"), "Loading films…");
    }
}
