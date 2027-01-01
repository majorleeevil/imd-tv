//! Settings › Playlists & Servers › Media Servers: signing in to Plex, Jellyfin, Emby, Stremio or a network share, and what was added.
use crate::tr::tr;
use crate::{engine::Engine, settings::when_updated, ui::{App, Row, Text, button, field, header, info, post, switch, text}};
use imd_core::{Error, Result, db::rows::ProviderRow, model::*, smb::{self, Share}, source::{jellyfin::{self, emby_base, jellyfin_base}, plex, share::{sort_out, walk}, skip_by_default, stremio}};
use std::{cell::{Cell, RefCell}, collections::HashSet, rc::Rc, sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}}, time::Duration};

pub const TYPES: [(ProviderType, &str); 5] = [(ProviderType::Plex, "Plex"), (ProviderType::Jellyfin, "Jellyfin"), (ProviderType::Emby, "Emby"), (ProviderType::Stremio, "Stremio"), (ProviderType::Smb, "SMB / NAS")];
/// (title, what it gives)
fn adding(t: ProviderType) -> (&'static str, &'static str) {
    match t {
        ProviderType::Plex => ("Add Plex Server", "Your Plex movies and TV shows, next to your playlist's"),
        ProviderType::Jellyfin => ("Add Jellyfin Server", "Your Jellyfin movies and TV shows, next to your playlist's"),
        ProviderType::Emby => ("Add Emby Server", "Your Emby movies and TV shows, next to your playlist's"),
        ProviderType::Smb => ("Add Network Share", "Movies and TV shows from a NAS or a computer's shared folder"),
        _ => ("Add Stremio Account", "Movies and series from the add-ons on your Stremio account"),
    }
}
pub fn rows(all: &[ProviderRow], s: &imd_core::settings::Settings) -> Vec<Row> {
    let mut l = vec![header("Servers")];
    for (t, name) in TYPES {
        let have = all.iter().filter(|p| p.r#type == t).map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ");
        l.push(crate::settings::sub(name, if have.is_empty() { adding(t).1 } else { &have }, ""));
    }
    l.extend([header("Updates"),
        crate::settings::numbers("Update Media Servers Every", "How often every media server downloads its films and series again in the background", imd_core::settings::UPDATE_HOURS.map(|h| (h, format!("{h} hours"))).to_vec(), s.num("serverUpdateHours"), |s, v| s.set("serverUpdateHours", v)),
        crate::settings::on(s, "Update on App Start", "Sync media servers each time the app opens, for new titles and watched status", "serverUpdateOnStart")]);
    l
}
/// One kind's page.
pub fn page(a: &Rc<App>, name: &str, all: &[ProviderRow]) -> Vec<Row> {
    let Some(&(t, _)) = TYPES.iter().find(|x| x.1 == name) else { return vec![] };
    let (title, note) = adding(t);
    let mut l = vec![button(title, note, "", move |a| start(a, t, false))];
    if t == ProviderType::Stremio {
        // shortcut: one playlist of add-ons by address; more add-ons join it.
        if !all.iter().any(|p| p.url == stremio::ADDONS_URL) { l.push(button("Add Add-Ons by URL", "For Nuvio and other Stremio add-on users: no account needed", "", move |a| start(a, t, true))); }
        l.push(info("Only direct links play: titles whose add-ons offer only torrents can't play here."));
    }
    if !a.e.keeps_logins { l.push(info("This computer has no place to keep passwords safely (a keyring), so servers have to be signed in to again after the app closes.")); }
    for p in all.iter().filter(|p| p.r#type == t) { let id = p.id; l.push(button(p.name.clone(), when_updated(a, p) + &if p.enabled { String::new() } else { format!(", {}", tr("switched off")) }, "›", move |a| server(a, id))); }
    l
}

// --- One that was added ---

fn server(a: &Rc<App>, id: i64) {
    a.job(move |e| e.db.provider(id), move |a, r| {
        let p = match r { Ok(Some(p)) => p, Ok(None) => return, Err(e) => return a.say(e.to_string()) };
        // `again`: another address or login, so everything is asked for anew.
        let save = move |a: &Rc<App>, p: ProviderRow, again: bool| {
            a.close_dialogs();
            let p = ProviderRow { last_sync: p.last_sync.filter(|_| !again), ..p };
            a.job(move |e| e.providers.update(&p), move |a, r| { if let Err(e) = r { a.say(e.to_string()); } a.data_changed(); if again { crate::settings::load(a, id); } else { server(a, id); } });
        };
        let edit = |title: &'static str, note: String, now: String, secret: bool, again: bool, f: fn(&ProviderRow, String) -> Option<ProviderRow>| {
            let q = p.clone();
            button(title, note, "", move |a| {
                let q = q.clone();
                let ok = move |a: &Rc<App>, t: String| match f(&q, t) { Some(p) => save(a, p, again), None => a.say("That can't be used here") };
                if secret { a.prompt_secret(title, "", ok) } else { a.prompt(title, "", &now, ok) }
            })
        };
        let some = |s: &String| Some(s.clone()).filter(|s| !s.is_empty());
        let mut l = vec![edit("Name", p.name.clone(), p.name.clone(), false, false, |p, t| (!t.is_empty()).then(|| ProviderRow { name: t, ..p.clone() }))];
        if p.r#type != ProviderType::Stremio { l.push(edit("Server Address", p.url.clone(), p.url.clone(), false, true, |p, t| (if p.r#type == ProviderType::Smb { smb::parse_address(&t).is_some() } else { url::Url::parse(&t).is_ok_and(|u| u.has_host()) }).then(|| ProviderRow { url: t.trim_end_matches('/').into(), ..p.clone() }))); }
        if p.url == stremio::ADDONS_URL { l.push(edit("Add Another Add-On", String::new(), "https://".into(), false, true, |p, t| { let new = stremio::addon_manifest(&t)?; let was = p.password.clone().unwrap_or_default(); Some(ProviderRow { password: Some(if was.lines().any(|l| l.trim_start_matches(stremio::ADDONS) == new) { was } else { format!("{was}\n{new}") }), ..p.clone() }) })); }
        if p.r#type == ProviderType::Smb {
            let user = p.username.clone().unwrap_or_default();
            l.push(edit("Username", some(&user).unwrap_or("Not set".into()), user, false, true, |p, t| Some(ProviderRow { username: Some(t), ..p.clone() })));
            l.push(edit("Password", if p.password.as_deref().unwrap_or("").is_empty() { "Not set" } else { "••••" }.into(), String::new(), true, true, |p, t| Some(ProviderRow { password: Some(t), ..p.clone() })));
        }
        { let q = p.clone(); l.push(switch("Use This Media Server", if p.enabled { "The app is showing this media server" } else { "Show this media server's films and series" }, p.enabled, move |a, on| save(a, ProviderRow { enabled: on, ..q.clone() }, false))); }
        l.push(button("Update Media Server Now", when_updated(a, &p), "", move |a| { a.close_dialogs(); crate::settings::load(a, id); }));
        for (k, t) in [(Kind::Movie, "Movies"), (Kind::Series, "Series")] {
            let q = p.clone();
            let on = p.loads(k);
            l.push(switch(t, if on { format!("Load {t} from This Media Server") } else { "Not loaded from this media server".into() }, on, move |a, on| {
                if !on && !q.loads(if k == Kind::Movie { Kind::Series } else { Kind::Movie }) { return a.say("A media server has to load something"); }
                if !on { a.close_dialogs(); return a.job(move |e| e.providers.stop_loading(id, k), move |a, r| { if let Err(e) = r { a.say(e.to_string()); } a.data_changed(); server(a, id); }); }
                let off = q.content_off.split(',').filter(|x| !x.is_empty() && *x != k.name()).collect::<Vec<_>>().join(",");
                save(a, ProviderRow { content_off: off, ..q.clone() }, true);
            }));
        }
        { let n = p.name.clone(); l.push(button("Delete Media Server", "Remove this media server from the app", "", move |a| { a.close_dialogs(); a.confirm(&format!("Delete {n}?"), "Its films, series and watch progress are removed.", "Delete", move |a| { a.play.left(a); a.alter(move |e| e.remove(id)); }); })); }
        l.push(button("Close", "", "", |a| a.close_dialogs()));
        a.ask(&p.name, l);
    });
}

// --- Adding one ---

enum Step {
    /// `link`: where the code is entered.
    Code { code: String, about: &'static str, link: Option<String> },
    Servers(Vec<plex::Server>),
    SignIn { wrong: Option<String> },
    /// The add-on that answered, if one did.
    Addon(Option<(String, String)>),
    Libraries(Vec<Category>, ProviderRow),
    Failed(String),
}
struct Flow {
    id: Cell<u64>, t: ProviderType,
    /// The work of the step on screen ends when this is set.
    stop: RefCell<Arc<AtomicBool>>,
    /// Jellyfin and Emby: the server's address; a share: as typed.
    base: RefCell<String>, name: RefCell<String>, user: Text, pass: Text,
    addons: RefCell<Vec<(String, String)>>, skip: RefCell<HashSet<String>>,
}
// Kept on this thread: work elsewhere names it by its number.
thread_local! { static NOW: RefCell<Option<Rc<Flow>>> = const { RefCell::new(None) }; }
fn flow(id: u64) -> Option<Rc<Flow>> { NOW.with_borrow(|n| n.clone().filter(|f| f.id.get() == id)) }

const CONNECTING: &str = "Connecting…";
const CHECKING: &str = "Checking your Plex account…";
fn cancel() -> Row { button("Cancel", "", "", |a| a.cancel_dialog()) }

fn start(a: &Rc<App>, t: ProviderType, by_address: bool) {
    let f = Rc::new(Flow { id: Cell::new(0), t, stop: Default::default(), base: Default::default(), name: RefCell::new(TYPES.iter().find(|x| x.0 == t).map_or("", |x| x.1).into()), user: text(""), pass: text(""), addons: Default::default(), skip: Default::default() });
    let g = f.clone();
    f.id.set(a.ask_with(adding(t).0, vec![info(CONNECTING), cancel()], None, None, Some(Rc::new(move |_| { g.stop.borrow().store(true, Relaxed); NOW.set(None); }))));
    NOW.set(Some(f.clone()));
    match t {
        ProviderType::Plex => work(a, &f, CHECKING, plex_code),
        ProviderType::Stremio if !by_address => work(a, &f, CONNECTING, stremio_code),
        _ => address(a, &f, ""),
    }
}
/// Off the screen thread; what comes of it is the next step, unless this was left. `tell` shows a step while it goes on.
fn work(a: &Rc<App>, f: &Rc<Flow>, what: &str, job: impl FnOnce(&Engine, &dyn Fn(Step), &AtomicBool) -> Result<Step> + Send + 'static) {
    let (id, stop) = (f.id.get(), Arc::new(AtomicBool::new(false)));
    f.stop.replace(stop.clone()).store(true, Relaxed);
    a.tell_in(id, vec![info(what), cancel()]);
    a.job(move |e| {
        let s = stop.clone();
        let tell = move |step: Step| { let s = s.clone(); post(move |a| if !s.load(Relaxed) && let Some(f) = flow(id) { show(a, &f, step); }); };
        let r = job(e, &tell, &stop);
        (!stop.load(Relaxed)).then(|| r.unwrap_or_else(|e| Step::Failed(e.to_string())))
    }, move |a, r| if let (Some(step), Some(f)) = (r, flow(id)) { show(a, &f, step); });
}
/// Two seconds, or less when it was left; true = go on.
fn wait(stop: &AtomicBool) -> bool { for _ in 0..20 { if stop.load(Relaxed) { return false; } std::thread::sleep(Duration::from_millis(100)); } true }

fn plex_auth(e: &Engine) -> plex::Auth { plex::Auth { http: e.http.clone(), client: e.providers.device_id() } }
fn plex_code(e: &Engine, tell: &dyn Fn(Step), stop: &AtomicBool) -> Result<Step> {
    let auth = plex_auth(e);
    let account = 'new: loop { // a code runs out after 15 minutes
        let (id, code) = auth.code()?;
        tell(Step::Code { code, about: "On your phone or computer, go to plex.tv/link and enter this code.", link: Some("https://plex.tv/link".into()) });
        while wait(stop) { match auth.entered(id) { Ok(Some(t)) => break 'new t, Err(Error::Http(404)) => continue 'new, Err(e) if !e.passing() => return Err(e), _ => {} } }
        return Err(Error::Cancelled);
    };
    let have: HashSet<String> = e.db.providers()?.into_iter().filter(|p| p.r#type == ProviderType::Plex).filter_map(|p| p.username).collect();
    let all = auth.servers(&account)?;
    if all.is_empty() { return Err(Error::data("This Plex account has no servers")); }
    let l: Vec<_> = all.into_iter().filter(|s| !have.contains(&s.client_id)).collect();
    if l.is_empty() { Err(Error::data("Every server on this Plex account is already added")) } else { Ok(Step::Servers(l)) }
}
fn row(t: ProviderType, name: &str, url: &str, user: &str, pass: &str) -> ProviderRow {
    ProviderRow { name: name.into(), r#type: t, url: url.into(), username: Some(user.into()), password: Some(pass.into()), content_off: Kind::Live.name().into(), enabled: true, merge_on: true, ..Default::default() }
}
fn unreachable(name: &str) -> Error { Error::data(format!("Can't reach {name} from this computer")) }
fn plex_server(a: &Rc<App>, f: &Rc<Flow>, s: plex::Server) {
    f.name.replace(s.name.clone());
    work(a, f, CHECKING, move |e, _, _| {
        let auth = plex_auth(e);
        let at = auth.reachable(&s).ok_or_else(|| unreachable(&s.name))?;
        Ok(Step::Libraries(auth.libraries(&at, &s.token)?, row(ProviderType::Plex, &s.name, &at, &s.client_id, &s.token)))
    });
}

fn address(a: &Rc<App>, f: &Rc<Flow>, wrong: &str) {
    let (title, about, was) = match f.t {
        ProviderType::Jellyfin => ("Jellyfin Server Address", "Enter it below as you would in the Jellyfin app, for example http://192.168.1.10:8096.", "http://"),
        ProviderType::Emby => ("Emby Server Address", "Enter it below as you would in the Emby app, for example http://192.168.1.10:8096.", "http://"),
        ProviderType::Smb => ("Network Share Address", "Enter it below, for example \\\\192.168.1.10\\Media or 192.168.1.10/Media/Films (SMB 2 or 3). Its folders become the categories.", ""),
        _ => ("Add-on Address", "The add-on's link, ending in manifest.json", "https://"),
    };
    let t = text(was);
    let (g, u) = (f.clone(), t.clone());
    let mut l = vec![header(title), info(about)];
    if !wrong.is_empty() { l.push(info(wrong)); }
    l.extend([field("Server Address", "", false, &t), button("Connect", "", "", move |a| { let typed = u.borrow().trim().to_string(); connect(a, &g, typed) }), cancel()]);
    a.tell_in(f.id.get(), l);
}
fn connect(a: &Rc<App>, f: &Rc<Flow>, typed: String) {
    match f.t {
        ProviderType::Smb => {
            let Some((server, share, _)) = smb::parse_address(&typed) else { return address(a, f, "Enter the address as \\\\server\\share") };
            f.base.replace(typed);
            f.name.replace(format!("\\\\{server}\\{share}"));
            show(a, f, Step::SignIn { wrong: None });
        }
        ProviderType::Stremio => work(a, f, CONNECTING, move |e, _, _| {
            // Never the typed address in a message or the log: it can hold keys.
            Ok(Step::Addon(stremio::addon_manifest(&typed).and_then(|u| Some((e.providers.stremio().addon(&u).ok()?.name, u))).map(|(n, u)| (u, n))))
        }),
        t => {
            let base = if t == ProviderType::Emby { emby_base(&typed) } else { jellyfin_base(&typed) };
            f.base.replace(base.clone());
            let (id, emby) = (f.id.get(), t == ProviderType::Emby);
            work(a, f, CONNECTING, move |e, tell, stop| {
                let auth = jellyfin::Auth::new(e.http.clone(), &e.providers.device_id(), emby);
                let (at, name) = auth.resolve(&base).map_err(|_| unreachable(&base))?;
                let (b, n) = (at.clone(), name.clone());
                post(move |_| if let Some(f) = flow(id) { f.base.replace(b); f.name.replace(n); });
                if !auth.has_codes(&at) { return Ok(Step::SignIn { wrong: None }); }
                loop {
                    let (code, secret) = auth.code(&at)?;
                    tell(Step::Code { code, about: "On a phone or computer signed in to Jellyfin, open Settings › Quick Connect and enter this code.", link: None });
                    let ok = loop { if !wait(stop) { return Err(Error::Cancelled); } match auth.approved(&at, &secret) { Ok(true) => break true, Err(Error::Http(404)) => break false, Err(e) if !e.passing() => return Err(e), _ => {} } };
                    if ok { let s = auth.with_code(&at, &secret)?; return Ok(Step::Libraries(auth.libraries(&at, &s)?, row(t, &name, &at, &s.user, &s.token))); }
                }
            });
        }
    }
}
fn sign_in(a: &Rc<App>, f: &Rc<Flow>) {
    let (t, base, name, user, pass) = (f.t, f.base.borrow().clone(), f.name.borrow().clone(), f.user.borrow().trim().to_string(), f.pass.borrow().clone());
    work(a, f, CONNECTING, move |e, _, _| {
        // Tried again with what was typed.
        let wrong = |e: Error| if matches!(e, Error::Http(401 | 403)) { Ok(Step::SignIn { wrong: Some("Wrong username or password".into()) }) } else { Err(e) };
        match t {
            ProviderType::Smb => {
                let (server, share, folder) = smb::parse_address(&base).ok_or_else(|| Error::data("Enter the address as \\\\server\\share"))?;
                let s = Share { server, share, folder, user, password: pass };
                let files = match walk(&s) { Ok(l) => l, Err(e) => return wrong(e) };
                let l = sort_out(&files).categories(&s.share);
                if l.is_empty() { return Err(Error::data("No video files found on the share")); }
                Ok(Step::Libraries(l, row(t, &s.share, format!("smb://{}/{}/{}", s.server, s.share, s.folder).trim_end_matches('/'), &s.user, &s.password)))
            }
            ProviderType::Stremio => match e.providers.stremio().with_password(&user, &pass) { Ok(key) => stremio_account(e, &key), Err(e) => Ok(Step::SignIn { wrong: Some(e.to_string()) }) },
            _ => {
                let auth = jellyfin::Auth::new(e.http.clone(), &e.providers.device_id(), t == ProviderType::Emby);
                let s = match auth.with_password(&base, &user, &pass) { Ok(s) => s, Err(e) => return wrong(e) };
                Ok(Step::Libraries(auth.libraries(&base, &s)?, row(t, &name, &base, &s.user, &s.token)))
            }
        }
    });
}
fn stremio_code(e: &Engine, tell: &dyn Fn(Step), stop: &AtomicBool) -> Result<Step> {
    let s = e.providers.stremio();
    loop { // a new code every ten minutes
        let (code, link) = s.code()?;
        let read = code.clone();
        tell(Step::Code { code, about: "Go to link.stremio.com on your phone or computer, sign in and enter this code.", link: Some(link) });
        for _ in 0..300 { if !wait(stop) { return Err(Error::Cancelled); } if let Some(k) = s.approved(&read) { return stremio_account(e, &k); } }
    }
}
fn stremio_account(e: &Engine, key: &str) -> Result<Step> {
    let l = stremio::catalogs(&e.providers.stremio().addons(key)?);
    if l.is_empty() { return Err(Error::data("The add-ons on this Stremio account have no movie or series catalogs")); }
    Ok(Step::Libraries(l, row(ProviderType::Stremio, "Stremio", "https://api.strem.io", "", key)))
}
fn addons_done(a: &Rc<App>, f: &Rc<Flow>) {
    let mut urls: Vec<String> = f.addons.borrow().iter().map(|x| x.0.clone()).collect();
    f.name.replace("Stremio add-ons".into());
    work(a, f, CONNECTING, move |e, _, _| {
        let s = e.providers.stremio();
        let key = |u: &[String]| format!("{}{}", stremio::ADDONS, u.join("\n"));
        let mut l = s.addons(&key(&urls))?;
        if l.iter().all(|a| a.catalogs.is_empty()) { urls.push(stremio::CINEMETA.into()); l.push(s.addon(stremio::CINEMETA)?); }
        Ok(Step::Libraries(stremio::catalogs(&l), row(ProviderType::Stremio, "Stremio add-ons", stremio::ADDONS_URL, "", &key(&urls))))
    });
}

fn show(a: &Rc<App>, f: &Rc<Flow>, step: Step) {
    let id = f.id.get();
    let with = |g: &Rc<Flow>, h: fn(&Rc<App>, &Rc<Flow>)| { let g = g.clone(); move |a: &Rc<App>| h(a, &g) };
    let rows = match step {
        Step::Code { code, about, link } => {
            let mut l = vec![crate::ui::code(format!("Code: {code}")), info(about)];
            if let Some(u) = link { l.push(button("Open the Page", u.trim_start_matches("https://").to_string(), "", move |a| open(a, &u))); }
            if f.t != ProviderType::Plex { l.push(button(if f.t == ProviderType::Stremio { "Use Email and Password" } else { "Use Username and Password" }, "", "", with(f, |a, f| { f.stop.borrow().store(true, Relaxed); show(a, f, Step::SignIn { wrong: None }); }))); }
            l.push(cancel());
            l
        }
        Step::Servers(l) => std::iter::once(header("Pick a Server")).chain(l.into_iter().map(|s| { let g = f.clone(); button(s.name.clone(), "", "", move |a| plex_server(a, &g, s.clone())) })).chain([cancel()]).collect(),
        Step::SignIn { wrong } => {
            let about = match f.t { ProviderType::Smb => "Enter the share's username and password below. Leave both empty for a guest share.", ProviderType::Stremio => "Enter your Stremio email and password below.", ProviderType::Emby => "Enter your Emby username and password below.", _ => "Enter your Jellyfin username and password below." };
            vec![header(format!("Sign in to {}", f.name.borrow())), info(wrong.unwrap_or(about.into())), field(if f.t == ProviderType::Stremio { "Email" } else { "Username" }, "", false, &f.user), field("Password", "", true, &f.pass), button("Sign in", "", "", with(f, sign_in)), cancel()]
        }
        Step::Addon(new) => {
            let wrong = if new.is_none() { "No Stremio add-on answered at that address" } else { "" };
            { let mut l = f.addons.borrow_mut(); if let Some(n) = new && !l.contains(&n) { l.push(n); } }
            let l = f.addons.borrow();
            if l.is_empty() { return address(a, f, wrong); }
            let mut rows = vec![header("Stremio Add-ons"), info(l.iter().map(|x| x.1.as_str()).collect::<Vec<_>>().join(", "))];
            if !wrong.is_empty() { rows.push(info(wrong)); }
            rows.extend([button("Continue", "", "", with(f, addons_done)), button("Add Another Add-On", "", "", with(f, |a, f| address(a, f, ""))), cancel()]);
            rows
        }
        Step::Libraries(l, p) => {
            *f.skip.borrow_mut() = l.iter().filter(|c| skip_by_default(&c.name)).map(|c| c.remote_id.clone()).collect();
            libraries(f, &Rc::new((l, p)))
        }
        Step::Failed(e) => vec![header("Couldn't add the server"), info(e), button("OK", "", "", |a| a.cancel_dialog())],
    };
    a.tell_in(id, rows);
}
fn libraries(f: &Rc<Flow>, x: &Rc<(Vec<Category>, ProviderRow)>) -> Vec<Row> {
    let mut l = vec![header(format!("Libraries to Load from {}", f.name.borrow()))];
    for c in &x.0 {
        let (g, y, id) = (f.clone(), x.clone(), c.remote_id.clone());
        l.push(switch(c.name.clone(), if c.kind == Kind::Movie { "Movies" } else { "Series" }, !f.skip.borrow().contains(&c.remote_id), move |a, on| {
            if on { g.skip.borrow_mut().remove(&id); } else { g.skip.borrow_mut().insert(id.clone()); }
            a.dialog_rows(libraries(&g, &y), Some(a.win().get_dialog_current()));
        }));
    }
    let (g, y) = (f.clone(), x.clone());
    l.push(button("Add Server", "Loads the libraries switched on above", "", move |a| add(a, &g, &y)));
    l.push(cancel());
    l
}
/// Goes on when the question is left.
fn add(a: &Rc<App>, f: &Rc<Flow>, x: &(Vec<Category>, ProviderRow)) {
    let id = f.id.get();
    let skip: Vec<String> = x.0.iter().map(|c| c.remote_id.clone()).filter(|c| f.skip.borrow().contains(c)).collect();
    if skip.len() == x.0.len() { return a.say("Switch on at least one library"); }
    let p = ProviderRow { skip_libraries: skip.join(","), ..x.1.clone() };
    a.tell_in(id, vec![header("Adding server…"), info(CONNECTING)]);
    a.job(move |e| {
        let new = e.providers.add(&p)?;
        let r = e.load(new, &|t| post(move |a| { a.tell_in(id, vec![header("Adding server…"), info(crate::settings::sentence(&t))]); }));
        // Nothing is left of one that couldn't be loaded.
        if r.is_err() && let Err(e) = e.remove(new) { log::warn!("not undone: {e}"); }
        r?;
        e.db.read(|c| c.query_row("SELECT (SELECT count(*) FROM movie WHERE providerId = ?1), (SELECT count(*) FROM series WHERE providerId = ?1)", [new], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))))
    }, move |a, r| {
        a.data_changed();
        let (title, about) = match r { Ok((m, s)) => ("Server added", format!("{m} movies, {s} series")), Err(e) => ("Couldn't add the server", e.to_string()) };
        if !a.tell_in(id, vec![header(title), info(about.clone()), button("OK", "", "", |a| a.cancel_dialog())]) { a.say(format!("{title}. {about}")); }
    });
}

// --- Trakt ---

pub const TRAKT: &str = "Adds the movies and episodes you finish to your Trakt history, marks what you’ve watched elsewhere, and shows your Trakt watchlist";
/// Settings › Movies & Series › Trakt.
pub fn trakt(a: &Rc<App>) -> Vec<Row> {
    let t = &a.e.trakt;
    let mut l = match t.account() {
        None => vec![button("Connect Trakt", TRAKT, "", trakt_connect)],
        Some(name) => vec![
            button("Update from Trakt Now", format!("Connected as {name}"), &Some(t.synced_at()).filter(|t| *t > 0).map(|t| crate::settings::updated_at(a, t)).unwrap_or_default(), |a| { a.say("Updating from Trakt…"); trakt_update(a); }),
            button("Disconnect Trakt", "Signs out on this computer. Your history stays on Trakt.", "", |a| a.confirm("Disconnect Trakt?", "Signs out on this computer. Your history stays on Trakt.", "Disconnect", |a| a.job(|e| e.trakt.disconnect(), |a, r| { if let Err(e) = r { a.say(e.to_string()); } a.vod.reload(a); a.pages.refresh(a); }))),
        ],
    };
    l.push(info("IMD TV uses Trakt but is not endorsed or certified by Trakt."));
    l
}
fn trakt_update(a: &Rc<App>) {
    a.job(|e| e.sync_trakt(true), |a, r| { if !matches!(r, Ok(true)) { a.say("Couldn’t connect to Trakt."); } else { a.say("Updated from Trakt"); } a.vod.reload(a); a.vod.progressed(a); a.pages.refresh(a); });
}
fn trakt_connect(a: &Rc<App>) {
    let stop = Arc::new(AtomicBool::new(false));
    let left = stop.clone();
    let id = a.ask_with("Connect Trakt", vec![info(CONNECTING), cancel()], None, None, Some(Rc::new(move |_| left.store(true, Relaxed))));
    a.job(move |e| {
        let c = e.trakt.code()?;
        let (code, url) = (c.code.clone(), c.url.clone());
        post(move |a| { a.tell_in(id, vec![crate::ui::code(format!("Code: {code}")), info(format!("On a phone or computer, open {} and enter this code", url.trim_start_matches("https://"))), button("Open the Page", url.trim_start_matches("https://").to_string(), "", move |a| open(a, &url)), cancel()]); });
        e.trakt.connect(&c, &|d| { let end = std::time::Instant::now() + d; while std::time::Instant::now() < end { if stop.load(Relaxed) { return false; } std::thread::sleep(Duration::from_millis(100)); } !stop.load(Relaxed) })
    }, move |a, r: Result<bool>| {
        if matches!(r, Ok(true)) { a.close_one(id); trakt_update(a); return a.pages.refresh(a); }
        // Left: nothing more to say.
        a.tell_in(id, vec![header("Couldn’t connect to Trakt."), button("Try Again", "", "", |a| { a.close_dialogs(); trakt_connect(a) }), cancel()]);
    });
}

/// A web page, in the browser.
pub fn open(a: &Rc<App>, url: &str) {
    // Tests press the button too.
    if crate::arg("--script").is_some() { return a.say(format!("Would open {url}")); }
    if let Err(e) = ::open::that_detached(url) { log::warn!("no browser: {e}"); a.say(format!("Open {url} in your browser")); }
}
