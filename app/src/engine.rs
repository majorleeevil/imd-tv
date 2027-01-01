//! What the screens ask for, without any screen: everything here may be slow and runs on worker threads.
use imd_core::{Error, Result, sports::client::{Answer, Espn}, backup::restore::Restored, db::{Db, one, rows::*}, epg::{guide::{self, CatchUpHistory}, importer, matcher}, follow, http::Http, logos::{LogoPacks, LogoRepo}, merge::{self, Picker}, model::*, now_ms, parental::{Unlocks, parental_locked}, providers::Providers, online_subs, record::Recordings, secrets::Secrets, settings::{GuideKind, Settings}, source::{PlaylistSource, catchup, m3u_catchup, server_zone::Zone, stream_headers::StreamRequest, xtream::XtreamSource}, sync::{Stage, SyncOptions}, tmdb::{self, Auto, Tmdb}, trakt::Trakt, lists::{self, RailItem, Selection, VodItem}};
use std::{collections::HashMap, path::{Path, PathBuf}, sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock, atomic::{AtomicBool, AtomicI64, Ordering}}, time::{Duration, Instant}};

pub struct Engine {
    /// The database couldn't be read at the start, so this is a new one.
    pub damaged: bool,
    pub db: Arc<Db>,
    pub http: Arc<Http>,
    pub sports: Espn,
    pub providers: Providers,
    pub picker: Picker,
    pub tmdb: Tmdb,
    pub trakt: Trakt,
    cache: PathBuf,
    pub logos: LogoRepo,
    pub packs: LogoPacks,
    pub catch_up: Mutex<CatchUpHistory>,
    pub unlocks: Mutex<Unlocks>,
    pub country: Option<String>,
    /// In English, as the categories' countries name it.
    pub language: String,
    /// "en".
    pub language_code: String,
    /// Saved logins can be read again after a restart.
    pub keeps_logins: bool,
    settings: RwLock<Settings>,
    settings_file: PathBuf,
    /// Opened series pages ask the same source again: an M3U playlist would otherwise be downloaded for each.
    sources: Mutex<Option<(i64, Arc<dyn PlaylistSource>)>>,
    /// One update of playlists or guides at a time.
    updating: Mutex<()>,
    /// Trending and the automatic library as last worked out, for each playlist.
    auto: Mutex<HashMap<(Kind, i64), Held>>,
    filling: AtomicBool,
    /// Whose stream the player holds, 0 for none: many logins allow one.
    pub watching: AtomicI64,
    /// And those Multi-Watch's players hold, one for each.
    pub tiled: Mutex<Vec<i64>>,
    recordings: OnceLock<Arc<Recordings<crate::record::Host>>>,
}

/// What the player opens: an address, or a file on a network share.
#[derive(Default)]
pub struct Opened { pub url: String, pub headers: Vec<(String, String)>, pub file: Option<(imd_core::smb::Share, String)>, pub subtitles: Vec<imd_player::SideFile> }

/// `of`: what it was worked out from; `known`: how many titles TMDB had been asked for.
struct Held { of: Vec<i64>, known: i64, at: Instant, auto: Arc<Auto> }

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

fn language_name(code: &str) -> &'static str {
    const NAMES: &[(&str, &str)] = &[("ar", "Arabic"), ("bg", "Bulgarian"), ("cs", "Czech"), ("da", "Danish"), ("de", "German"), ("el", "Greek"), ("en", "English"), ("es", "Spanish"), ("fi", "Finnish"), ("fr", "French"),
        ("he", "Hebrew"), ("hi", "Hindi"), ("hr", "Croatian"), ("hu", "Hungarian"), ("it", "Italian"), ("ja", "Japanese"), ("ko", "Korean"), ("nb", "Norwegian"), ("nl", "Dutch"), ("no", "Norwegian"), ("pl", "Polish"),
        ("pt", "Portuguese"), ("ro", "Romanian"), ("ru", "Russian"), ("sk", "Slovak"), ("sl", "Slovenian"), ("sq", "Albanian"), ("sr", "Serbian"), ("sv", "Swedish"), ("th", "Thai"), ("tr", "Turkish"), ("uk", "Ukrainian"),
        ("vi", "Vietnamese"), ("zh", "Chinese")];
    NAMES.iter().find(|n| n.0 == code).map_or("English", |n| n.1)
}

/// What is asked for, from the first typed letter to a saved row, when a playlist is added or changed.
#[derive(Clone, Default)]
pub struct Typed { pub kind: ProviderType, pub name: String, pub url: String, pub user: String, pub pass: String, pub agent: String, pub guides: String, pub off: String }

fn delays(s: &str) -> std::collections::BTreeMap<String, i64> { s.lines().filter_map(|l| { let (k, v) = l.rsplit_once('=')?; Some((k.to_string(), v.parse().ok()?)).filter(|x| !x.0.is_empty()) }).collect() }
fn some(s: &str) -> Option<String> { Some(s.trim()).filter(|s| !s.is_empty()).map(Into::into) }

/// The playlist to save, or what is wrong with what was typed.
pub fn playlist_of(t: &Typed, old: Option<&ProviderRow>) -> std::result::Result<ProviderRow, String> {
    use imd_core::source::{dispatcharr::dispatcharr_base, stalker::{is_valid_mac, StalkerLogin}};
    let typed = t.url.trim();
    let file = t.kind == ProviderType::M3u && (Path::new(typed).is_absolute() || typed.starts_with("file:"));
    let url = if file { typed.to_string() } else if t.kind == ProviderType::Dispatcharr { dispatcharr_base(typed) } else { typed.trim_end_matches('/').to_string() };
    let host = if file { Path::new(typed).file_stem().map(|s| s.to_string_lossy().into_owned()) } else {
        url::Url::parse(&url).ok().filter(|u| matches!(u.scheme(), "http" | "https")).and_then(|u| Some(u.host_str()?.to_string())).filter(|h| !h.is_empty())
    };
    let Some(host) = host else { return Err("Enter the full address, starting with http:// or https://".into()) };
    if t.kind == ProviderType::Stalker && !is_valid_mac(&t.user) { return Err("Enter the MAC address as six pairs, like 00:1A:79:12:34:56".into()); }
    if t.kind == ProviderType::Xtream && (t.user.trim().is_empty() || t.pass.is_empty()) { return Err("Enter the username and password".into()); }
    let (user, pass) = match t.kind {
        ProviderType::Stalker => {
            // The boxes' serial and device ids stay as they were: this form only asks for the serial.
            let was = StalkerLogin::from(old.and_then(|o| o.username.as_deref()), old.and_then(|o| o.password.as_deref()));
            (Some(t.user.trim().to_uppercase()), StalkerLogin { serial: some(&t.pass), ..was }.packed())
        }
        ProviderType::Dispatcharr => (None, some(&t.pass)),
        ProviderType::M3u => (None, None),
        _ => (some(&t.user), Some(t.pass.clone())),
    };
    let guides: Vec<&str> = t.guides.split([',', ' ', '\n']).map(str::trim).filter(|u| !u.is_empty()).collect();
    let row = old.cloned().unwrap_or(ProviderRow { enabled: true, merge_on: true, content_off: t.off.clone(), epg_override_urls: guides.join("\n"), ..Default::default() });
    Ok(ProviderRow { name: some(&t.name).unwrap_or(host), r#type: t.kind, url, username: user, password: pass, user_agent: some(&t.agent), ..row })
}

/// The episode a series' main button plays, where it starts, and whether that carries on: the last one begun, else the one after
/// the last watched (the first again after the finale), else the first.
pub fn next_episode<'a>(episodes: &'a [Episode], rows: &[ProgressRow]) -> Option<(&'a Episode, i64, bool)> {
    let mut eps: Vec<&Episode> = episodes.iter().collect();
    eps.sort_by_key(|e| (e.season, e.number));
    let first = *eps.first()?;
    let at = |r: &ProgressRow| eps.iter().position(|e| e.remote_id == r.episode);
    let Some(last) = rows.iter().filter(|r| at(r).is_some()).max_by_key(|r| (r.updated_at, at(r))) else { return Some((first, 0, false)) };
    let i = at(last)?;
    Some(if last.completed { (eps.get(i + 1).copied().unwrap_or(first), 0, false) } else { (eps[i], last.position_ms, true) })
}
pub fn episode_after<'a>(episodes: &'a [Episode], id: &str) -> Option<&'a Episode> {
    let mut eps: Vec<&Episode> = episodes.iter().collect();
    eps.sort_by_key(|e| (e.season, e.number));
    eps.get(eps.iter().position(|e| e.remote_id == id)? + 1).copied()
}

impl Engine {
    pub fn open(dir: &Path, cache: &Path, secrets: Secrets) -> Result<Engine> {
        std::fs::create_dir_all(dir)?;
        std::fs::create_dir_all(cache)?;
        let locale = sys_locale::get_locale().unwrap_or("en-GB".into());
        let mut parts = locale.split(['-', '_', '.']);
        let language_code = parts.next().unwrap_or("en").to_lowercase();
        let language = language_name(&language_code).to_string();
        let country = parts.find(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_uppercase())).map(String::from);
        let keeps_logins = secrets.persistent;
        let (file, secrets) = (dir.join("imdtv.db"), Arc::new(secrets));
        let (db, damaged) = match Db::open(&file, secrets.clone()) {
            // Set aside, not deleted: someone may still get something out of it.
            Err(Error::Damaged) => {
                let t = now_ms();
                for end in ["", "-wal", "-shm"] { let f = dir.join(format!("imdtv.db{end}")); if f.exists() { std::fs::rename(f, dir.join(format!("damaged-{t}.db{end}")))?; } }
                log::error!("the database was damaged and is now damaged-{t}.db");
                (Db::open(&file, secrets)?, true)
            }
            r => (r?, false),
        };
        let db = Arc::new(db);
        // Tests have everything from the pretend provider.
        let http = Arc::new(crate::arg("--web").map_or_else(Http::new, |base| Http::pretending(&base)));
        let settings_file = dir.join("settings.json");
        let sports = cache.join("espn");
        // Tests have the scores from the pretend provider.
        let sports = match crate::arg("--scores") {
            None => Espn::new(http.clone(), sports),
            Some(from) => { let http = http.clone(); Espn::with(sports, Box::new(move |url| {
                let r = http.send(&format!("{from}?u={}", url::form_urlencoded::byte_serialize(url.as_bytes()).collect::<String>()), &Default::default())?;
                Ok(Answer { status: r.status(), retry: None, body: r.text(32 << 20)? })
            })) }
        };
        Ok(Engine {
            sports,
            providers: Providers::new(db.clone(), http.clone()), tmdb: Tmdb::new(http.clone(), db.clone()), trakt: Trakt::new(http.clone(), db.clone()), cache: std::path::absolute(cache)?, language_code, auto: Default::default(), filling: Default::default(), logos: LogoRepo::new(http.clone(), dir.join("logos"), country.clone()), packs: LogoPacks::new(dir.join("logopack")),
            catch_up: Mutex::new(CatchUpHistory::open(dir.join("catchup.json"))), settings: RwLock::new(Settings::load(&settings_file)),
            damaged, db, http, settings_file, country, language, keeps_logins, picker: Default::default(), unlocks: Default::default(), sources: Default::default(), watching: Default::default(), tiled: Default::default(), recordings: Default::default(), updating: Default::default(),
        })
    }

    pub fn has_recordings(&self, r: Arc<Recordings<crate::record::Host>>) { let _ = self.recordings.set(r); }
    pub fn rec(&self) -> &Arc<Recordings<crate::record::Host>> { self.recordings.get().expect("set right after the engine") }

    pub fn settings(&self) -> Settings { self.settings.read().unwrap_or_else(|e| e.into_inner()).clone() }
    pub fn change(&self, f: impl FnOnce(&mut Settings)) -> Result<()> {
        let mut s = self.settings.write().unwrap_or_else(|e| e.into_inner());
        f(&mut s);
        *s = s.clone().clamped();
        s.save(&self.settings_file)
    }
    /// After a change to what decides a merge; nothing is written when it comes out the same.
    pub fn merge_again(&self) -> Result<()> {
        for p in self.providers.in_order()? { merge::apply_auto(&self.db, p.id, self.sync_options().merge)?; }
        Ok(())
    }
    pub fn save_playlist(&self, p: &ProviderRow) -> Result<()> { self.providers.update(p)?; self.merge_again() } // its words to leave out decide merges too
    pub fn sync_options(&self) -> SyncOptions { let s = self.settings(); SyncOptions { keep_language: s.match_tv_language.then(|| self.language.clone()), merge: (&s).into(), ..Default::default() } }

    // --- Watching ---

    pub fn channel(&self, id: i64) -> Result<Option<ChannelRow>> { self.db.read(|c| one(c, "SELECT * FROM channel WHERE id = ?", [id], ChannelRow::from_row)) }
    pub fn on_now(&self, channel: i64, now: i64) -> Result<Option<ProgrammeRow>> { Ok(guide::window(&self.db, &[channel], now, now + 1)?.remove(&channel).unwrap_or_default().into_iter().find(|p| p.start <= now && now < p.stop)) }

    /// The PIN is needed before `channel` may be seen, showing a programme rated `age`: what to remember the unlock by. The lock is
    /// read from the database: the list on screen may be older than the lock.
    pub fn channel_needs_pin(&self, channel: i64, age: Option<i64>, key: &str) -> Result<bool> {
        let s = self.settings();
        if !s.parental_on { return Ok(false); }
        let locked = self.db.read(|c| c.query_row("SELECT coalesce(max(ch.parentalLock OR coalesce(k.parentalLock, 0)), 1) FROM channel ch LEFT JOIN category k ON k.id = ch.categoryId WHERE ch.id = ?", [channel], |r| r.get::<_, bool>(0)))?;
        Ok(lock(&self.unlocks).needs_pin(&s, parental_locked(&s, locked, age), key, now_ms()))
    }
    pub fn title_needs_pin(&self, category: Option<i64>, key: &str) -> Result<bool> {
        let s = self.settings();
        let Some(k) = category.filter(|_| s.parental_on) else { return Ok(false) };
        let locked = self.db.read(|c| one(c, "SELECT parentalLock FROM category WHERE id = ?", [k], |r| r.get::<_, bool>(0)))?.unwrap_or(false);
        // Films and series carry no rating: only their category counts.
        Ok(lock(&self.unlocks).needs_pin(&s, locked && s.parental_pin.is_some(), key, now_ms()))
    }

    /// The copy of a live channel to play now, and what to open.
    pub fn live(&self, channel: i64) -> Result<(ChannelRow, StreamRequest)> {
        let row = self.picker.pick(&self.db, &self.http, channel, self.settings().merge_by)?.ok_or_else(|| Error::data("That channel is no longer in the playlist"))?;
        let mut r = self.providers.play(row.provider_id, &row.stream_url)?;
        if let Some(t) = &row.drm_type { r.keys = imd_core::source::drm::keys(&imd_core::model::Drm { r#type: t.clone(), key: row.drm_key.clone() }, &self.http, &r.url, &r.headers)?; }
        Ok((row, r))
    }

    /// A channel's own sound delay (1.5's "key=ms" lines; an address in a key may hold "=", never a line break).
    pub fn channel_delay(&self, channel: i64) -> Result<Option<i64>> {
        let Some(c) = self.channel(channel)? else { return Ok(None) };
        Ok(delays(self.settings().word("channelAudioDelays")).remove(&format!("{}:{}", c.provider_id, c.remote_id)))
    }
    pub fn set_channel_delay(&self, channel: i64, ms: Option<i64>) -> Result<()> {
        let Some(c) = self.channel(channel)? else { return Ok(()) };
        let key = format!("{}:{}", c.provider_id, c.remote_id);
        self.change(|s| { let mut l = delays(s.word("channelAudioDelays")); match ms { Some(ms) => { l.insert(key, ms); } None => { l.remove(&key); } } s.set("channelAudioDelays", l.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("\n")); })
    }

    /// The copy of a channel that has the archive: itself, else the one merged into it that keeps the most days.
    pub fn catch_up_source(&self, channel: i64) -> Result<Option<ChannelRow>> {
        let Some(own) = self.channel(channel)? else { return Ok(None) };
        if own.archive_days.is_some() || !own.merge_head { return Ok(Some(own)); }
        Ok(merge::sources(&self.db, channel)?.into_iter().filter(|c| c.archive_days.is_some()).max_by_key(|c| c.archive_days).or(Some(own)))
    }
    /// Links to try, best first, for a programme that has been on.
    pub fn catch_up(&self, channel: i64, start: i64, stop: i64) -> Result<Vec<StreamRequest>> {
        let Some(ch) = self.catch_up_source(channel)? else { return Ok(vec![]) };
        let Some(p) = self.db.provider(ch.provider_id)? else { return Ok(vec![]) };
        self.catch_up_links(&p, &ch, start, stop, now_ms())?.iter().map(|u| self.providers.play(p.id, u)).collect()
    }
    fn catch_up_links(&self, p: &ProviderRow, ch: &ChannelRow, start: i64, stop: i64, now: i64) -> Result<Vec<String>> {
        let own = p.catch_up_offset_minutes * 60_000;
        if p.r#type == ProviderType::M3u {
            let packed = ch.catchup_source.as_deref();
            if let Some(u) = m3u_catchup::url(&ch.stream_url, packed, start + own, stop + own, now) { return Ok(vec![u]); }
            if packed.and_then(|s| s.split('|').next()) != Some("xc") { return Ok(vec![]); }
        }
        let zone = if p.r#type == ProviderType::Xtream {
            let text = |s: &Option<String>| s.clone().unwrap_or_default();
            XtreamSource::new(&p.url, text(&p.username), text(&p.password), p.stream_format, self.http.clone(), p.user_agent.clone()).server_time_zone()
        } else { None };
        let guide = self.db.epg_sources(p.id)?.into_iter().find(|g| g.origin == ORIGIN_PLAYLIST).map_or(0, |g| g.offset_minutes);
        let shift = own - guide * 60_000;
        Ok(catchup::urls(&ch.stream_url, start + shift, stop + shift, zone.unwrap_or(Zone::Local)))
    }

    /// Asked again for the next series: the playlist's own source is kept until another playlist is asked.
    fn source(&self, provider: i64) -> Result<Arc<dyn PlaylistSource>> {
        let mut kept = lock(&self.sources);
        if let Some((id, s)) = &*kept && *id == provider { return Ok(s.clone()); }
        let p = self.db.provider(provider)?.ok_or_else(|| Error::data("That playlist is gone"))?;
        let s: Arc<dyn PlaylistSource> = self.providers.source_for(&p).into();
        *kept = Some((provider, s.clone()));
        Ok(s)
    }
    /// Lets go of what series pages were read from.
    pub fn forget_source(&self) { *lock(&self.sources) = None; }
    pub fn film(&self, id: i64) -> Result<Option<MovieRow>> { self.db.read(|c| one(c, "SELECT * FROM movie WHERE id = ?", [id], MovieRow::from_row)) }
    pub fn series(&self, id: i64) -> Result<Option<SeriesRow>> { self.db.read(|c| one(c, "SELECT * FROM series WHERE id = ?", [id], SeriesRow::from_row)) }
    /// What to open for a film or an episode (`remote_id`), and the subtitle files its server keeps beside it.
    pub fn title(&self, provider: i64, link: &str, remote_id: &str) -> Result<Opened> {
        if link.starts_with("smb:") { return Ok(Opened { file: Some(self.providers.share_file(provider, link)?), ..Default::default() }); }
        let request = self.providers.play(provider, link)?;
        // Not having them is no reason not to play.
        let subtitles = self.providers.side_subtitles(provider, remote_id).unwrap_or_else(|e| { log::info!("no subtitles beside it: {e}"); vec![] });
        Ok(Opened { url: request.url, headers: request.headers, file: None, subtitles: subtitles.into_iter().map(|s| imd_player::SideFile { url: s.url, title: s.label, language: s.language }).collect() })
    }
    /// From the site picked in Settings, for a film or an episode (season, number).
    pub fn online_subtitles(&self, name: &str, year: Option<i64>, part: Option<(i64, i64)>) -> Option<imd_player::SideFile> {
        let s = self.settings();
        let site = online_subs::SITES.iter().find(|x| x.0 == s.word("onlineSubs") && x.0 != "OFF")?;
        let language = s.subtitle_language.clone().unwrap_or(self.language_code.clone());
        let f = online_subs::find(&self.http, site.0, &self.db.secret("onlineSubs")?, &online_subs::Wanted { name, year, part, language: &language }, &self.cache.join("online-subs"))?;
        Some(imd_player::SideFile { url: f.to_string_lossy().into(), title: Some(site.1.into()), language: Some(language) })
    }
    /// Every direct link a title's Stremio add-ons give, as (what they call it, address).
    pub fn sources(&self, provider: i64, link: &str) -> Result<Vec<(String, String)>> { self.source(provider)?.links(link, false) }
    /// A media server's picture asks for its login.
    pub fn signed(&self, url: &str) -> String {
        if !imd_core::secrets::has_login_placeholders(url) { return url.into(); }
        let p = self.db.providers().unwrap_or_default().into_iter().find(|p| p.r#type.media_server() && !p.url.is_empty() && url.starts_with(&p.url));
        imd_core::secrets::with_login(url, p.and_then(|p| p.login()).as_ref())
    }
    /// Tells what else keeps count where a title was left, from what was just saved here.
    pub fn left(&self, provider: i64, kind: Kind, item: i64, episode: &str) {
        match self.progress_of(provider, kind, item) {
            Ok(l) => if let Some(p) = l.get(episode) {
                self.providers.report(provider, kind, item, episode, p.position_ms, p.duration_ms, p.completed);
                if let Err(e) = self.trakt.watched(std::slice::from_ref(p)) { log::warn!("Trakt isn't told: {e}"); }
            },
            Err(e) => log::warn!("not told where a title was left: {e}"),
        }
    }
    pub fn mark(&self, provider: i64, kind: Kind, item: i64, episodes: &[String], on: bool) -> Result<()> {
        let length = self.progress_of(provider, kind, item)?;
        for x in episodes { lists::set_watched(&self.db, provider, kind, item, x, on)?; }
        // Slow: a server call or two each.
        for x in episodes { self.providers.report(provider, kind, item, x, 0, length.get(x).map_or(0, |p| p.duration_ms), on); }
        if on { let now = self.progress_of(provider, kind, item)?; self.trakt.watched(&episodes.iter().filter_map(|x| now.get(x).cloned()).collect::<Vec<_>>()) }
        else { self.trakt.unwatched(&episodes.iter().map(|x| ProgressRow { provider_id: provider, kind, item_id: item, position_ms: 0, duration_ms: 0, updated_at: 0, completed: false, episode: x.clone() }).collect::<Vec<_>>()) }
    }
    /// Out of Continue Watching; a media server is told too, or it would come back from there.
    pub fn forget_place(&self, provider: i64, kind: Kind, item: i64) -> Result<()> {
        let was = self.progress_of(provider, kind, item)?;
        lists::remove_from_continue(&self.db, provider, kind, item)?;
        for p in was.values().filter(|p| !p.completed) { self.providers.report(provider, kind, item, &p.episode, 0, p.duration_ms, false); }
        self.trakt.unwatched(&was.into_values().collect::<Vec<_>>()) // else its next update marks them again, and the series is back
    }
    pub fn clear_history(&self) -> Result<()> { lists::clear_history(&self.db)?; self.trakt.cleared() }
    /// False: Trakt couldn't be reached.
    pub fn sync_trakt(&self, force: bool) -> Result<bool> { Ok(self.trakt.sync(force, &self.vod_in_use(Kind::Movie)?)) }
    /// Asks the media servers what was watched elsewhere, each at most every five minutes, and Trakt every half hour. True when something was new.
    pub fn places_elsewhere(&self) -> Result<bool> {
        let new = self.providers.in_order()?.iter().filter(|p| p.enabled).fold(false, |any, p| self.providers.import_resume(p.id) || any);
        let was = self.trakt.synced_at();
        self.sync_trakt(false)?;
        Ok(new || self.trakt.synced_at() != was)
    }
    /// Only Xtream and media servers say more about a film than their list did.
    pub fn film_detail(&self, m: &MovieRow) -> Result<Option<MovieDetail>> {
        if self.db.provider(m.provider_id)?.is_none_or(|p| p.r#type != ProviderType::Xtream && !p.r#type.media_server()) { return Ok(None); }
        self.source(m.provider_id)?.movie_detail(&m.remote_id).map(Some)
    }
    /// The episodes are kept too: "Unwatched favourites" counts them.
    pub fn series_detail(&self, s: &SeriesRow) -> Result<SeriesDetail> {
        let d = self.source(s.provider_id)?.series_detail(&s.remote_id)?;
        self.db.tx(|c| {
            for e in &d.episodes {
                EpisodeRow { id: 0, series_id: s.id, remote_id: e.remote_id.clone(), season: e.season, number: e.number, title: e.title.clone(), plot: e.plot.clone(), thumb: e.thumb.clone(), duration_secs: e.duration_secs, stream_url: e.stream_url.clone() }.insert(c)?;
            }
            Ok(())
        })?;
        Ok(d)
    }

    // --- TMDB ---

    fn vod_in_use(&self, k: Kind) -> Result<Vec<i64>> { self.providers.active()?.map_or(Ok(vec![]), |a| self.providers.in_use(a, k)) }
    /// The playlists' own titles of those TMDB names.
    pub fn titles_named(&self, keys: &[String]) -> Vec<(VodItem, Kind)> {
        self.tmdb.find(keys, &|k| self.vod_in_use(k), &self.language, &self.settings()).unwrap_or_else(|e| { log::warn!("titles not found: {e}"); vec![] })
    }
    /// The watchlist's titles the playlists have.
    fn watchlist(&self, k: Kind) -> Vec<i64> { let l = self.trakt.watchlist(); if l.is_empty() { vec![] } else { self.titles_named(&l).into_iter().filter(|x| x.1 == k).map(|x| x.0.id).collect() } }
    /// Films or series: the categories, Trending and the genres before the playlist's own. True when those two are to be worked out again.
    pub fn vod_rail(&self, active: i64, k: Kind, s: &Settings) -> Result<(Vec<RailItem>, bool)> {
        let mut l = lists::rail(&self.db, active, k, s, self.country.as_deref())?;
        let (auto, old) = self.auto(k, active, s)?;
        let item = |selection, title: &str, n: usize| RailItem { selection, title: title.into(), count: n as i64, locked: false };
        let wanted = self.watchlist(k).len();
        let extra = (wanted > 0).then(|| item(Selection::Watchlist, "Trakt Watchlist", wanted)).into_iter().chain((!auto.trending.is_empty()).then(|| item(Selection::Trending, "Trending", auto.trending.len()))).chain(auto.genres.iter().map(|(g, n, ids)| item(Selection::TitleGenre(*g), n, ids.len()))).collect::<Vec<_>>();
        let at = l.iter().position(|i| matches!(i.selection, Selection::Category(_))).unwrap_or(l.len());
        l.splice(at..at, extra);
        Ok((l, old))
    }
    /// An entry's titles, `most` of them.
    pub fn vod_titles(&self, provider: i64, k: Kind, sel: Selection, most: Option<usize>, s: &Settings) -> Result<Vec<VodItem>> {
        let held = || lock(&self.auto).get(&(k, provider)).map(|h| h.auto.clone()).unwrap_or_default();
        let ids = match sel {
            Selection::Watchlist => self.watchlist(k),
            Selection::Trending => held().trending.clone(),
            Selection::TitleGenre(g) => held().genres.iter().find(|x| x.0 == g).map(|x| x.2.clone()).unwrap_or_default(),
            _ => return match most { Some(n) => lists::first_titles(&self.db, provider, k, sel, n, s), None if k == Kind::Movie => lists::movies(&self.db, provider, sel, s), None => lists::series(&self.db, provider, sel, s) },
        };
        lists::titles_of(&self.db, k, &ids[..most.unwrap_or(ids.len()).min(ids.len())], s)
    }
    /// What is held, and whether it is old. While TMDB is still being asked about a library, every two minutes will do.
    fn auto(&self, k: Kind, active: i64, s: &Settings) -> Result<(Arc<Auto>, bool)> {
        let (library, trending) = (s.on("vodAutoLibrary"), s.on("vodTrending"));
        if !self.tmdb.has_key() || !(library || trending) { lock(&self.auto).clear(); return Ok(Default::default()); }
        let (of, known) = self.auto_of(k, active, s)?;
        Ok(match lock(&self.auto).get(&(k, active)) {
            None => (Default::default(), true),
            Some(h) => (h.auto.clone(), h.of != of || h.known != known && (!self.filling.load(Ordering::Relaxed) || h.at.elapsed() > Duration::from_secs(120))),
        })
    }
    fn auto_of(&self, k: Kind, active: i64, s: &Settings) -> Result<(Vec<i64>, i64)> {
        let mut of = vec![active, s.on("vodAutoLibrary") as i64, s.on("vodAutoLibraryAll") as i64, s.on("vodTrending") as i64, self.number(&format!("trending_at_{}", k.name()), 0.0) as i64];
        of.extend(self.providers.in_use(active, k)?);
        of.extend(tmdb::library_stamp(&self.db, k)?);
        Ok((of, self.db.read(|c| c.query_row("SELECT count(*) FROM tmdb_title", [], |r| r.get(0)))?))
    }
    pub fn auto_again(&self, k: Kind, active: i64) -> Result<()> {
        let s = self.settings();
        let (of, known) = self.auto_of(k, active, &s)?;
        let every = self.providers.in_use(active, k)?;
        let own = if s.on("vodAutoLibraryAll") { every.clone() } else { vec![active] };
        let a = tmdb::auto(&self.db, k, s.on("vodAutoLibrary").then_some(&own), s.on("vodTrending").then_some(&every), &self.language)?;
        lock(&self.auto).insert((k, active), Held { of, known, at: Instant::now(), auto: Arc::new(a) });
        Ok(())
    }
    /// Asks TMDB about the library, unless that is already going on; ends when both are switched off.
    pub fn fill_library(&self) {
        let on = || { let s = self.settings(); (s.on("vodAutoLibrary"), s.on("vodTrending")) };
        if !self.tmdb.has_key() || on() == (false, false) || self.filling.swap(true, Ordering::AcqRel) { return; }
        let pause = |mut t: Duration| { while !t.is_zero() { let n = t.min(Duration::from_secs(1)); std::thread::sleep(n); t -= n; if !on().0 { return false; } } true };
        let r = self.tmdb.fill(on().0, on().1, &self.language_code, &|k| tmdb::library(&self.db, k, &self.vod_in_use(k)?), &|| crate::ui::post(|a| a.vod.reload(a)), &pause);
        self.filling.store(false, Ordering::Release);
        if let Err(e) = r { log::info!("the automatic library stopped: {e}"); }
    }
    /// An episode's intro and recap: a media server's own, or from IntroDB's list.
    pub fn intro(&self, x: &VodItem, ep: &Episode) -> Vec<tmdb::SkipPart> {
        let (s, season, number) = (self.settings(), ep.season, ep.number);
        if self.db.provider(x.provider_id).ok().flatten().is_some_and(|p| p.r#type.media_server()) {
            let at = self.source(x.provider_id).and_then(|s| s.intro(&ep.remote_id)).unwrap_or_else(|e| { log::info!("no intro: {e}"); None });
            return at.into_iter().map(|(from, to)| tmdb::SkipPart { from, to, recap: false }).collect();
        }
        if !s.on("introDb") || !s.on("tmdbOn") { return vec![]; }
        let Some(id) = self.tmdb.imdb_id(&x.name, x.year) else { return vec![] };
        tmdb::intro_parts(&self.http, &id, season, number).unwrap_or_else(|e| { log::info!("no intro: {e}"); vec![] })
    }

    // --- Keeping up to date ---

    /// Playlists and guides that are due (`all`: every one now). `say` tells what is being done; true when something changed.
    pub fn update(&self, all: bool, starting: bool, say: &dyn Fn(String)) -> Result<bool> {
        let _one = lock(&self.updating);
        let s = self.settings();
        let mut changed = false;
        for p in self.providers.in_order()?.into_iter().filter(|p| p.enabled) {
            let server = p.r#type.media_server();
            let force = all || starting && if server { s.on("serverUpdateOnStart") } else { s.playlist_update_on_start };
            let hours = if server { s.num("serverUpdateHours").max(1) } else { s.playlist_update_hours };
            let mut on = |st: Stage| say(format!("{}: {}", p.name, stage_text(&st)));
            let r = if force { self.providers.sync_now(p.id, &self.sync_options(), &mut on).map(Some) } else { self.providers.sync_if_stale(p.id, hours, &self.sync_options(), &mut on) };
            match r {
                Ok(Some(_)) => { changed = true; self.after_sync(p.id); }
                Ok(None) => {}
                Err(e) => log::warn!("{} not updated: {e}", p.name),
            }
        }
        Ok(self.guides(None, all || starting && s.epg_update_on_start || changed && s.epg_update_on_playlist_change, say)? || changed)
    }
    /// Every guide now.
    pub fn update_guides(&self, say: &dyn Fn(String)) -> Result<()> { let _one = lock(&self.updating); self.guides(None, true, say).map(|_| ()) }
    fn after_sync(&self, provider: i64) {
        self.forget_source();
        // The server's own channels may have changed with it.
        if let Some(r) = self.recordings.get() { r.forget_server(provider); }
        let s = self.settings();
        if let Err(e) = self.packs.rematch(&self.db, provider) { log::warn!("logo pack: {e}"); }
        if s.logo_order.contains(&imd_core::settings::LogoKind::OpenSource) && let Err(e) = self.logos.refresh(&self.db, provider, s.logo_countries.as_deref()) { log::warn!("logos: {e}"); }
    }
    /// A playlist just added or changed: its lists, then its guide. `say` hears both; the lists failing is the error.
    pub fn load(&self, provider: i64, say: &dyn Fn(String)) -> Result<()> {
        let _one = lock(&self.updating);
        let r = self.providers.sync_now(provider, &self.sync_options(), &mut |st| say(stage_text(&st)));
        // The channels are in and only films or series failed (a huge or rate-limited portal): keep them.
        if let Err(e) = r && !imd_core::lists::has_channels(&self.db, provider).unwrap_or(false) { return Err(e); }
        Ok(())
    }
    pub fn load_guide(&self, provider: i64, say: &dyn Fn(String)) {
        let _one = lock(&self.updating);
        self.after_sync(provider);
        if let Err(e) = self.guides(Some(provider), true, say) { log::warn!("guide: {e}"); }
    }
    /// Guides of `only` or of every playlist in use: those past their time, or `all`. True when anything was read or matched.
    fn guides(&self, only: Option<i64>, all: bool, say: &dyn Fn(String)) -> Result<bool> {
        let s = self.settings();
        let active = self.providers.active()?;
        let mut changed = false;
        for p in self.providers.in_order()?.into_iter().filter(|p| !p.r#type.media_server() && (p.enabled || Some(p.id) == active) && only.is_none_or(|o| o == p.id)) {
            if all && s.guide_kinds.contains(&GuideKind::OpenSource) && (Some(p.id) == active || s.open_guides_all)
                && let Err(e) = importer::sync_share(&self.db, &self.http, p.id, &self.language) { log::warn!("open guide list: {e}"); }
            let mut on = |g: importer::ImportProgress| {
                // The playlist's own guide is in: shown now, not when the last of the open ones is.
                if g.stage == importer::ImportStage::Downloading && g.i == 2 { match matcher::rematch(&self.db, p.id, &s) { Ok(_) => crate::ui::post(|a| a.data_changed()), Err(e) => log::warn!("guide not matched: {e}") } }
                say(format!("{} {} ({} of {})", if g.stage == importer::ImportStage::Downloading { "Guide:" } else { "Saving guide:" }, g.source, g.i, g.n));
            };
            let r = if all { importer::import(&self.db, &self.http, p.id, &s, &mut on)? } else { importer::import_overdue(&self.db, &self.http, p.id, &s, &mut on)? };
            if all || r.imported > 0 { say("Matching the guide".into()); matcher::rematch(&self.db, p.id, &s)?; changed = true; }
        }
        // The programmes the rules look for may be in it, or have moved.
        if changed && let Some(r) = self.recordings.get() && let Err(e) = r.apply_rules() { log::warn!("recording rules: {e}"); }
        Ok(changed)
    }
    /// After a restore or a copy from the TV box: its settings, and guides for what came with it.
    pub fn after_restore(&self, r: &Restored, say: &dyn Fn(String)) -> Result<()> {
        self.change(|s| *s = r.settings.clone())?;
        let _one = lock(&self.updating);
        for &p in &r.added { self.after_sync(p); }
        self.guides(None, r.guide_changed || !r.added.is_empty(), say)?;
        Ok(())
    }
    /// Copies the TV box this computer follows; true when it had something new.
    pub fn follow(&self, force: bool, say: &dyn Fn(String)) -> Result<bool> {
        let r = follow::client::pull(&self.providers, &self.settings(), &self.sync_options(), force, &mut |name, st| say(format!("{name}: {}", stage_text(&st))))?;
        if let Some(r) = &r { self.after_restore(r, say)?; }
        Ok(r.is_some())
    }
    pub fn remove(&self, provider: i64) -> Result<()> {
        self.providers.remove(provider)?;
        self.forget_source();
        if let Err(e) = self.packs.remove(&self.db, provider).and_then(|_| self.logos.prune_custom(&self.db)) { log::warn!("logos of a removed playlist: {e}"); }
        Ok(())
    }
    pub fn progress_of(&self, provider: i64, kind: Kind, item: i64) -> Result<HashMap<String, ProgressRow>> {
        Ok(self.db.read(|c| imd_core::db::all(c, "SELECT * FROM progress WHERE providerId = ? AND kind = ? AND itemId = ?", (provider, kind, item), ProgressRow::from_row))?.into_iter().map(|p| (p.episode.clone(), p)).collect())
    }
    pub fn number(&self, name: &str, or: f64) -> f64 { self.db.state(name).ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(or) }
    pub fn keep(&self, name: &str, value: impl ToString) { if let Err(e) = self.db.set_state(name, Some(&value.to_string())) { log::warn!("{name} not saved: {e}"); } }
}

pub fn stage_text(s: &Stage) -> String {
    let kind = |k: &Kind| match k { Kind::Live => "channels", Kind::Movie => "films", Kind::Series => "series" };
    match s {
        Stage::Connecting => "connecting".into(),
        Stage::Loading { kind: k, done: Some(n), total: Some(t) } => format!("loading {}, {n} of {t}", kind(k)),
        Stage::Loading { kind: k, .. } => format!("loading {}", kind(k)),
        Stage::Loaded { kind: k, items } => items.map_or(format!("no {}", kind(k)), |n| format!("{n} {}", kind(k))),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn engine() -> (PathBuf, Engine) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!("imdtv-app-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let e = Engine::open(&d, &d.join("cache"), Secrets::session()).unwrap();
        (d, e)
    }
    fn ep(id: &str, season: i64, number: i64) -> Episode { Episode { remote_id: id.into(), season, number, title: id.into(), ..Default::default() } }
    fn seen(id: &str, at: i64, pos: i64, done: bool) -> ProgressRow { ProgressRow { kind: Kind::Series, episode: id.into(), updated_at: at, position_ms: pos, completed: done, ..Default::default() } }

    #[test] fn the_next_episode() {
        let eps = [ep("c", 2, 1), ep("a", 1, 1), ep("b", 1, 2)];
        let next = |r: &[ProgressRow]| next_episode(&eps, r).map(|(e, at, on)| (e.remote_id.clone(), at, on)).unwrap();
        assert_eq!(next(&[]), ("a".into(), 0, false));
        assert_eq!(next(&[seen("a", 1, 0, true), seen("b", 2, 50_000, false)]), ("b".into(), 50_000, true));
        assert_eq!(next(&[seen("b", 2, 0, true)]), ("c".into(), 0, false));
        assert_eq!(next(&[seen("c", 2, 0, true)]), ("a".into(), 0, false));
        assert_eq!(next(&[seen("gone", 9, 5, false)]), ("a".into(), 0, false));
        assert_eq!(episode_after(&eps, "b").unwrap().remote_id, "c");
        // A season marked at once, in whatever order the rows come.
        assert_eq!((next(&[seen("b", 2, 0, true), seen("a", 2, 0, true)]), next(&[seen("a", 2, 0, true), seen("b", 2, 0, true)])), (("c".into(), 0, false), ("c".into(), 0, false)));
        assert!(episode_after(&eps, "c").is_none() && next_episode(&[], &[]).is_none());
    }
    #[test] fn what_was_typed_becomes_a_playlist() {
        let t = |kind, url: &str, user: &str, pass: &str| Typed { kind, url: url.into(), user: user.into(), pass: pass.into(), ..Default::default() };
        let x = playlist_of(&t(ProviderType::Xtream, " http://tv.example:8080/ ", " me ", "p w "), None).unwrap();
        assert_eq!((x.name.as_str(), x.url.as_str(), x.username.as_deref(), x.password.as_deref(), x.enabled), ("tv.example", "http://tv.example:8080", Some("me"), Some("p w "), true));
        for bad in [t(ProviderType::Xtream, "tv.example", "a", "b"), t(ProviderType::Xtream, "http://h", "", "b"), t(ProviderType::Stalker, "http://h", "00:1A", ""), t(ProviderType::M3u, "ftp://h/x", "", ""), t(ProviderType::M3u, "", "", "")] { assert!(playlist_of(&bad, None).is_err(), "{}", bad.url); }
        assert_eq!(playlist_of(&t(ProviderType::M3u, std::env::temp_dir().join("my tv.m3u").to_str().unwrap(), "", ""), None).unwrap().name, "my tv");
        // Editing keeps what the form doesn't show.
        let old = ProviderRow { id: 7, name_strip: "UK".into(), username: Some("00:1A:79:12:34:56".into()), password: Some("s1\ndev1".into()), ..Default::default() };
        let e = playlist_of(&t(ProviderType::Stalker, "http://h/c", "00:1a:79:12:34:57", "s2"), Some(&old)).unwrap();
        assert_eq!((e.id, e.name_strip.as_str(), e.username.as_deref(), e.password.as_deref()), (7, "UK", Some("00:1A:79:12:34:57"), Some("s2\ndev1")));
    }
    #[test] fn what_decides_a_merge_merges_again() {
        let (_d, e) = engine();
        let p = ProviderRow { name: "P".into(), url: "http://h".into(), enabled: true, merge_on: true, ..Default::default() };
        let id = e.db.save_provider(&p).unwrap();
        e.db.tx(|c| { for r in ["One HD", "One SD"] { ChannelRow { provider_id: id, remote_id: r.into(), name: r.into(), stream_url: format!("http://h/{r}"), ..Default::default() }.insert(c)?; } Ok(()) }).unwrap();
        let merged = || e.db.read(|c| c.query_row("SELECT count(*) FROM channel WHERE mergedInto IS NOT NULL", [], |r| r.get::<_, i64>(0))).unwrap();
        e.change(|s| s.merge_channels = true).unwrap();
        e.merge_again().unwrap();
        assert_eq!(merged(), 1);
        e.save_playlist(&ProviderRow { id, merge_on: false, ..p }).unwrap();
        assert_eq!(merged(), 0);
    }
    #[test] fn a_locked_channel_needs_the_pin_whatever_the_list_says() {
        let (_d, e) = engine();
        let p = e.db.save_provider(&ProviderRow { name: "P".into(), url: "http://h".into(), enabled: true, ..Default::default() }).unwrap();
        let (cat, a, b) = e.db.tx(|c| {
            let cat = CategoryRow { provider_id: p, remote_id: "1".into(), name: "Adults".into(), parental_lock: true, ..Default::default() }.insert(c)?;
            let ch = |r: &str, cat| ChannelRow { provider_id: p, remote_id: r.into(), name: r.into(), stream_url: format!("http://h/{r}"), category_id: cat, ..Default::default() }.insert(c);
            Ok((cat, ch("a", Some(cat))?, ch("b", None)?))
        }).unwrap();
        assert!(!e.channel_needs_pin(a, None, "k").unwrap(), "parental controls are off");
        e.change(|s| { s.parental_on = true; s.parental_pin = Some("x:y".into()); }).unwrap();
        assert!(e.channel_needs_pin(a, None, "k").unwrap() && !e.channel_needs_pin(b, None, "k").unwrap());
        assert!(e.channel_needs_pin(b, Some(18), "k").unwrap(), "rated above the limit");
        assert!(e.channel_needs_pin(999, None, "k").unwrap(), "a channel that isn't there");
        assert!(e.title_needs_pin(Some(cat), "v").unwrap() && !e.title_needs_pin(None, "v").unwrap());
        lock(&e.unlocks).unlock(&e.settings(), "k", 0);
        assert!(!e.channel_needs_pin(a, None, "k").unwrap());
    }
    #[test] fn catch_up_links_for_each_type() {
        let (_d, e) = engine();
        let p = ProviderRow { r#type: ProviderType::M3u, catch_up_offset_minutes: 60, ..Default::default() };
        let ch = |url: &str, src: Option<&str>| ChannelRow { stream_url: url.into(), catchup_source: src.map(Into::into), ..Default::default() };
        let start = 1_763_542_800_000;
        let links = |p: &ProviderRow, c: &ChannelRow| e.catch_up_links(p, c, start, start + 1_800_000, start + 7_200_000).unwrap();
        assert_eq!(links(&p, &ch("http://h/a.m3u8", Some("shift|"))), [format!("http://h/a.m3u8?utc={}&lutc={}", start / 1000 + 3600, start / 1000 + 7200)]);
        assert_eq!(links(&p, &ch("http://h/live/~iptvu~/~iptvp~/7.ts", Some("xc|"))).len(), 2);
        assert!(links(&ProviderRow { r#type: ProviderType::Stalker, ..Default::default() }, &ch("stalker://1", None)).is_empty());
    }
    #[test] fn a_damaged_database_is_set_aside() {
        let (d, e) = engine();
        e.db.save_provider(&ProviderRow { name: "P".into(), ..Default::default() }).unwrap();
        assert!(!e.damaged);
        drop(e);
        std::fs::write(d.join("imdtv.db"), vec![b'x'; 9000]).unwrap();
        // With its journal there SQLite mends the file.
        let _ = std::fs::remove_file(d.join("imdtv.db-wal"));
        let e = Engine::open(&d, &d.join("cache"), Secrets::session()).unwrap();
        assert!(e.damaged && e.db.providers().unwrap().is_empty());
        assert!(std::fs::read_dir(&d).unwrap().flatten().any(|f| f.file_name().to_string_lossy().starts_with("damaged-") && std::fs::read(f.path()).unwrap().starts_with(b"xxx")));
        drop(e);
        assert!(!Engine::open(&d, &d.join("cache"), Secrets::session()).unwrap().damaged);
    }
}
