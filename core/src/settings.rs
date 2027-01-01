//! Settings, under the names 1.5 gives them in backups and sync. Ones this app doesn't use yet are kept in `other` and passed on.
use crate::model::{SortBy, named};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::{path::Path, sync::LazyLock};

named!(LogoKind { Playlist = "PLAYLIST", OpenSource = "OPEN_SOURCE", Pack = "PACK", Epg = "EPG" });
named!(GuideKind { Playlist = "PLAYLIST", User = "USER", OpenSource = "OPEN_SOURCE" });
named!(VideoAspect { Auto = "AUTO", Wide = "WIDE", Standard = "STANDARD", Fill = "FILL" });
named!(MergeBy { Resolution = "RESOLUTION", Latency = "LATENCY" });
named!(VodSort { Playlist = "PLAYLIST", Az = "AZ", Added = "ADDED" });
named!(AgeLimit { A12 = "A12", Pg = "PG", A15 = "A15", A18 = "A18" });
named!(UnlockFor { App = "APP", EveryTime = "EVERY_TIME", Programme = "PROGRAMME" });
impl AgeLimit { pub fn age(self) -> i64 { match self { Self::Pg => 8, Self::A12 => 12, Self::A15 => 15, Self::A18 => 18 } } }

/// Settings this app uses but keeps in [`Settings::other`], under 1.5's names, with what they are until someone picks.
/// All are 1.5's defaults but `guideDisplay`: logos show in the guide.
static EXTRA: LazyLock<Map<String, Value>> = LazyLock::new(|| serde_json::from_str(r#"{
        "autoplayOnScroll": false, "okFullScreen": false, "askFromStart": false, "showLiveBadge": true, "wrapChannelList": false, "guideTimeoutSec": 0,
        "nameGuideAuto": false, "nameGuideChannels": [], "simpleMode": false, "whatsNewOn": true, "updateCheck": true, "channelTiles": false, "groupsAbovePlaylists": false, "autoGuide": false, "autoGuideCountry": "", "genreGroups": false, "guideDisplay": "BOTH", "arrowsSkip": true, "showPing": false,
        "guideRows": 5, "headerSize": "LARGE", "previewFade": true, "multiLineGuide": false, "channelWidth": "MEDIUM", "markPlaying": false,
        "playlistColours": false, "playlistInGuide": false, "playlistInPlayer": false, "playerTags": true, "playerDescription": false, "playerClockMode": "OFF",
        "titleSize": "LARGE", "epgTextSize": "MEDIUM", "descScrollSec": 3, "logoSize": "MEDIUM", "logoEven": false, "logoLeft": false, "vodTitleSize": "LARGE", "dateFormat": "DM",
        "topMenuOrder": [], "topMenuNames": {}, "topMenuHidden": [], "topMenuStyle": "ICON_NAME", "topMenuDim": "LIGHT", "topMenuOpenOnHighlight": false, "autoHideMenu": false, "showNavHints": true,
        "theme": "CELESTIAL_GLASS", "themeLooks": {}, "appFont": "", "themeColour": "DEFAULT", "themeDark": false, "customColours": "", "dpadKeys": "", "zapLeftRight": false, "backLastChannel": false,
        "multiLayout": "TILES", "multiFrame": false, "multiAddTile": true, "multiNames": true, "homeOn": true, "homeHidden": [], "homeOrder": [], "homeChannels": "", "homeSportCats": [],
        "tmdbOn": false, "tmdbTag": true, "tmdbDetails": false, "introDb": false, "vodTrending": false, "vodAutoLibrary": false, "vodAutoLibraryAll": true,
        "showOverlayRecents": true, "channelAudioDelays": "", "backToFullScreen": false, "backToCategories": false, "railOpenOnFocus": false,
        "recordingOn": false, "recordButtons": true, "startEarlyMin": 2, "endLateMin": 5, "keepAwake": true, "oneDownload": false, "timeshiftMinutes": 0, "liveDir": "", "shortcuts": [], "reminderSwitch": false, "recordDir": "", "serverUpdateHours": 24, "onlineSubs": "OFF", "externalPlayer": false, "externalPlayerPath": "", "serverUpdateOnStart": false
    }"#).expect("the usual settings"));

pub const UPDATE_HOURS: [i64; 4] = [6, 12, 24, 48];

/// A list of names: unknown ones are left out.
fn known<'de, D: Deserializer<'de>, T: Deserialize<'de> + Named>(d: D) -> Result<Vec<T>, D::Error> {
    let mut out: Vec<T> = Vec::new();
    for n in Vec::<String>::deserialize(d)? { if let Some(v) = T::find(&n) && !out.contains(&v) { out.push(v); } }
    Ok(out)
}
/// An unknown order reads as not picked.
fn sort_by<'de, D: Deserializer<'de>>(d: D) -> Result<Option<SortBy>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.and_then(|s| SortBy::parse(&s)))
}
trait Named: Sized + PartialEq { fn find(s: &str) -> Option<Self>; }
impl Named for LogoKind { fn find(s: &str) -> Option<Self> { Self::parse(s) } }
impl Named for GuideKind { fn find(s: &str) -> Option<Self> { Self::parse(s) } }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub last_channel_on_start: bool,
    pub start_on_favourite: bool,
    pub epg_update_interval_hours: i64,
    pub epg_update_on_start: bool,
    pub epg_update_on_playlist_change: bool,
    pub epg_days_to_keep: i64,
    pub epg_past_days: i64,
    pub playlist_update_hours: i64,
    pub playlist_update_on_start: bool,
    pub match_tv_language: bool,
    #[serde(deserialize_with = "known")] pub logo_order: Vec<LogoKind>,
    pub logo_countries: Option<Vec<String>>,
    /// The guides' order. Written as `guideKinds`, as 1.5 does.
    #[serde(deserialize_with = "known")] pub guide_kinds: Vec<GuideKind>,
    pub guides_off: Vec<String>,
    pub open_guides_all: bool,
    pub borrow_sibling_guide: bool,
    pub hide_header_channels: bool,
    pub remove_name_symbols: bool,
    pub capitalise_names: bool,
    pub show_date_time: bool,
    pub show_date: bool,
    #[serde(rename = "clock24h")] pub clock_24h: bool,
    #[serde(rename = "clock12Colon")] pub clock_12_colon: bool,
    pub show_recent: bool,
    pub show_catch_up_category: bool,
    pub show_category_counts: bool,
    pub show_channel_numbers: bool,
    pub number_per_category: bool,
    pub all_channels: bool,
    pub categories_az: bool,
    pub global_groups: bool,
    pub groups_above_playlists: bool,
    pub favourites_per_playlist: bool,
    #[serde(deserialize_with = "sort_by")] pub favourites_sort_by: Option<SortBy>,
    pub rail_other_playlists: bool,
    pub rail_docked: bool,
    pub merge_channels: bool,
    pub merge_across: bool,
    pub merge_by: MergeBy,
    pub catch_up_on: bool,
    pub video_aspect: VideoAspect,
    pub live_subtitles_on: bool,
    pub subtitles_on: bool,
    pub subtitle_language: Option<String>,
    pub subtitle_background: bool,
    pub vod_audio_language: Option<String>,
    pub vod_tabs: bool,
    pub vod_sort: VodSort,
    pub vod_all_one_list: bool,
    pub vod_tidy_titles: bool,
    pub vod_recently_added: bool,
    pub vod_unwatched_favs: bool,
    pub continue_first: bool,
    pub continue_wide: bool,
    pub continue_episode: bool,
    pub vod_two_rows: bool,
    /// SportsHub's tab. Nothing is asked for until its page opens, or reminders are on.
    pub sports_tab: bool,
    pub spoiler_free: bool,
    pub sports_reminders: bool,
    /// The sports offered, by [`crate::sports::Sport::key`].
    pub sports: Vec<String>,
    /// The one shown, or "all".
    pub sports_sport: String,
    /// Followed competitions ("soccer/eng.1") and teams ("soccer:362:Aston Villa").
    pub sports_leagues: Vec<String>,
    pub sports_teams: Vec<String>,
    pub sports_preview_fade: bool,
    pub sports_team_results: bool,
    pub sports_focus_preview: bool,
    pub sports_followed_only: bool,
    pub autoplay_next: bool,
    pub skip_forward_s: i64,
    pub skip_back_s: i64,
    pub info_bar_sec: i64,
    pub buffer_seconds: i64,
    pub audio_delay_ms: i64,
    pub parental_on: bool,
    pub parental_pin: Option<String>,
    pub parental_word: Option<String>,
    pub age_limit: AgeLimit,
    pub unlock_for: UnlockFor,
    pub lock_unrated: bool,
    pub lock_settings: bool,
    /// Everything else a backup or a TV box gave.
    #[serde(flatten)] pub other: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            last_channel_on_start: true, start_on_favourite: false, epg_update_interval_hours: 12, epg_update_on_start: false, epg_update_on_playlist_change: true, epg_days_to_keep: 7, epg_past_days: 1,
            playlist_update_hours: 24, playlist_update_on_start: false, match_tv_language: false, logo_order: vec![LogoKind::Playlist, LogoKind::OpenSource], logo_countries: None,
            guide_kinds: vec![GuideKind::Playlist, GuideKind::User, GuideKind::OpenSource], guides_off: vec![], open_guides_all: false, borrow_sibling_guide: true, hide_header_channels: false,
            remove_name_symbols: false, capitalise_names: false, show_date_time: true, show_date: true, clock_24h: true, clock_12_colon: false, show_recent: true, show_catch_up_category: true,
            show_category_counts: true, show_channel_numbers: true, number_per_category: false, all_channels: false, categories_az: false, global_groups: false, groups_above_playlists: false,
            favourites_per_playlist: false, favourites_sort_by: None, rail_other_playlists: true, rail_docked: false, merge_channels: false, merge_across: false, merge_by: MergeBy::Resolution, catch_up_on: true,
            video_aspect: VideoAspect::Auto, live_subtitles_on: false, subtitles_on: false, subtitle_language: None, subtitle_background: true, vod_audio_language: None, vod_tabs: true, vod_sort: VodSort::Playlist,
            vod_all_one_list: false, vod_tidy_titles: false, vod_recently_added: false, vod_unwatched_favs: false, continue_first: false, continue_wide: false, continue_episode: false, vod_two_rows: false,
            sports_tab: true, spoiler_free: false, sports_reminders: false, sports: crate::sports::Sport::ALL.iter().map(|s| s.key().into()).collect(), sports_sport: "soccer".into(), sports_leagues: vec![], sports_teams: vec![],
            sports_preview_fade: true, sports_team_results: false, sports_focus_preview: true, sports_followed_only: false, autoplay_next: true, skip_forward_s: 0, skip_back_s: 0, info_bar_sec: 5,
            buffer_seconds: 0, audio_delay_ms: 0, parental_on: false, parental_pin: None, parental_word: None, age_limit: AgeLimit::A12, unlock_for: UnlockFor::App, lock_unrated: false, lock_settings: false,
            other: Map::new(),
        }
    }
}

impl Settings {
    /// What `key` of [`EXTRA`] is: a value of another kind than expected reads as the default.
    fn extra(&self, key: &str) -> &Value {
        let usual = EXTRA.get(key).unwrap_or_else(|| panic!("{key} is not in EXTRA"));
        self.other.get(key).filter(|v| std::mem::discriminant(*v) == std::mem::discriminant(usual)).unwrap_or(usual)
    }
    pub fn on(&self, key: &str) -> bool { self.extra(key).as_bool().unwrap_or(false) }
    pub fn num(&self, key: &str) -> i64 { self.extra(key).as_i64().unwrap_or(0) }
    pub fn word(&self, key: &str) -> &str { self.extra(key).as_str().unwrap_or("") }
    pub fn words(&self, key: &str) -> Vec<String> { self.extra(key).as_array().map_or(vec![], |l| l.iter().filter_map(|v| v.as_str().map(Into::into)).collect()) }
    pub fn names(&self, key: &str) -> Map<String, Value> { self.extra(key).as_object().cloned().unwrap_or_default() }
    pub fn set(&mut self, key: &str, v: impl Into<Value>) { assert!(EXTRA.contains_key(key), "{key} is not in EXTRA"); self.other.insert(key.into(), v.into()); }
    /// As it was before anyone picked anything.
    pub fn reset(&mut self, keys: &[&str]) { for k in keys { self.other.remove(*k); } }

    /// Settings from a backup or a TV box, with older names read as 1.5 reads them. `now`'s stay for any it doesn't name.
    pub fn from_json(given: &Map<String, Value>, now: &Settings) -> Settings {
        let Ok(Value::Object(mut all)) = serde_json::to_value(now) else { return now.clone() };
        for (k, v) in given { all.insert(k.clone(), v.clone()); }
        // Before "Your EPG sources" was its own kind, the order was `guideOrder`: it goes right after the playlist's, or last.
        let kinds = |k: &str| given.get(k).and_then(Value::as_array).map_or(vec![], |a| a.iter().filter_map(|v| GuideKind::parse(v.as_str()?)).collect());
        if kinds("guideKinds").is_empty() && given.contains_key("guideOrder") {
            let mut v: Vec<GuideKind> = kinds("guideOrder");
            if !v.is_empty() && !v.contains(&GuideKind::User) { v.insert(v.iter().position(|&k| k == GuideKind::Playlist).map_or(v.len(), |i| i + 1), GuideKind::User); }
            all.insert("guideKinds".into(), v.iter().map(|k| Value::from(k.name())).collect());
        }
        // One bad value shouldn't lose the rest: anything unreadable keeps what this computer had.
        let mine = serde_json::to_value(now).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default();
        let read = |m: &Map<String, Value>| serde_json::from_value::<Settings>(Value::Object(m.clone())).ok();
        if read(&all).is_none() {
            let mut safe = mine.clone();
            for (k, v) in &all { let old = safe.insert(k.clone(), v.clone()); if read(&safe).is_none() { match old { Some(o) => { safe.insert(k.clone(), o); } None => { safe.remove(k); } } } }
            all = safe;
        }
        read(&all).unwrap_or_else(|| now.clone()).clamped()
    }

    pub fn clamped(mut self) -> Self {
        let d = Self::default();
        if !UPDATE_HOURS.contains(&self.epg_update_interval_hours) { self.epg_update_interval_hours = 12; }
        if !UPDATE_HOURS.contains(&self.playlist_update_hours) { self.playlist_update_hours = 24; }
        self.epg_days_to_keep = self.epg_days_to_keep.clamp(1, 14);
        self.epg_past_days = self.epg_past_days.clamp(0, 7);
        self.audio_delay_ms = self.audio_delay_ms.clamp(-1000, 1000);
        if self.logo_order.is_empty() { self.logo_order = d.logo_order; }
        if self.guide_kinds.is_empty() { self.guide_kinds = d.guide_kinds; }
        // Without a PIN nothing could be opened again.
        self.parental_on &= self.parental_pin.is_some();
        self
    }

    /// A missing or damaged file gives the defaults; a damaged one is kept beside it.
    pub fn load(path: &Path) -> Settings {
        let Ok(bytes) = std::fs::read(path) else { return Self::default() };
        match serde_json::from_slice::<Map<String, Value>>(&bytes) {
            Ok(m) => Self::from_json(&m, &Self::default()),
            Err(_) => { let _ = std::fs::rename(path, path.with_extension("damaged")); Self::default() }
        }
    }
    pub fn save(&self, path: &Path) -> crate::Result<()> { write_whole(path, &serde_json::to_vec_pretty(self)?) }
}

/// Writes beside the file and then swaps, so a crash leaves the old one.
pub fn write_whole(path: &Path, bytes: &[u8]) -> crate::Result<()> {
    let failed = |e: std::io::Error| crate::Error::data(format!("Couldn't save: {e}"));
    let tmp = path.with_extension("new");
    std::fs::File::create(&tmp).and_then(|mut f| { std::io::Write::write_all(&mut f, bytes)?; f.sync_all() }).map_err(failed)?;
    std::fs::rename(&tmp, path).map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn json(s: &str) -> Map<String, Value> { serde_json::from_str(s).unwrap() }

    #[test] fn unknown_settings_come_through() {
        let s = Settings::from_json(&json(r#"{"theme":"TELETEXT","sportsTeams":["soccer:362:Aston Villa"],"clock24h":false}"#), &Settings::default());
        assert!(!s.clock_24h);
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["theme"], "TELETEXT");
        assert_eq!(v["sportsTeams"][0], "soccer:362:Aston Villa");
        assert_eq!(v["clock24h"], false);
    }
    #[test] fn a_box_s_choice_is_used_and_a_damaged_one_reads_as_the_default() {
        let mut s = Settings::from_json(&json(r#"{"okFullScreen":true,"headerSize":"SMALL","guideRows":"many","topMenuOrder":["LIVE",3],"playerTags":false}"#), &Settings::default());
        assert_eq!((s.on("okFullScreen"), s.word("headerSize"), s.num("guideRows"), s.words("topMenuOrder"), s.on("playerTags")), (true, "SMALL", 5, vec!["LIVE".to_string()], false));
        assert!(s.on("previewFade") && !s.on("logoEven"));
        s.set("guideRows", 7);
        assert_eq!(serde_json::to_value(&s).unwrap()["guideRows"], 7);
        s.reset(&["guideRows"]);
        assert_eq!(s.num("guideRows"), 5);
    }
    #[test] fn what_it_does_not_name_stays() {
        let now = Settings { merge_channels: true, ..Default::default() };
        assert!(Settings::from_json(&json(r#"{"clock24h":false}"#), &now).merge_channels);
    }
    #[test] fn unknown_choices_read_as_the_default_and_one_bad_value_loses_only_itself() {
        let s = Settings::from_json(&json(r#"{"videoAspect":"ROUND","logoOrder":["EPG","NEW","EPG"],"epgDaysToKeep":"many","showRecent":false}"#), &Settings::default());
        assert_eq!((s.video_aspect, s.logo_order, s.epg_days_to_keep, s.show_recent), (VideoAspect::Auto, vec![LogoKind::Epg], 7, false));
    }
    #[test] fn older_guide_orders_get_your_sources() {
        let kinds = |j: &str| Settings::from_json(&json(j), &Settings::default()).guide_kinds;
        assert_eq!(kinds(r#"{"guideOrder":["OPEN_SOURCE","PLAYLIST"]}"#), [GuideKind::OpenSource, GuideKind::Playlist, GuideKind::User]);
        assert_eq!(kinds(r#"{"guideOrder":["OPEN_SOURCE"]}"#), [GuideKind::OpenSource, GuideKind::User]);
        assert_eq!(kinds(r#"{"guideOrder":["PLAYLIST"],"guideKinds":["PLAYLIST"]}"#), [GuideKind::Playlist]);
    }
    #[test] fn unknown_names_read_as_1_5_reads_them() {
        let now = Settings { guide_kinds: vec![GuideKind::OpenSource], favourites_sort_by: Some(SortBy::Az), ..Default::default() };
        let read = |j: &str| Settings::from_json(&json(j), &now);
        assert_eq!(read(r#"{"favouritesSortBy":"NEW"}"#).favourites_sort_by, None);
        assert_eq!(read(r#"{"favouritesSortBy":"NUMBER"}"#).favourites_sort_by, Some(SortBy::Number));
        for j in [r#"{"guideOrder":["NEW"]}"#, r#"{"guideOrder":[]}"#] { assert_eq!(read(j).guide_kinds, Settings::default().guide_kinds, "{j}"); }
        assert_eq!(read(r#"{"guideKinds":["NEW"],"guideOrder":["PLAYLIST"]}"#).guide_kinds, [GuideKind::Playlist, GuideKind::User]);
    }
    #[test] fn no_pin_no_lock() { assert!(!Settings::from_json(&json(r#"{"parentalOn":true}"#), &Settings::default()).parental_on) }
    #[test] fn saved_and_loaded_and_a_damaged_file_is_kept() {
        let d = crate::db::tempfile_dir::Dir::new();
        let p = d.0.join("settings.json");
        let s = Settings { subtitle_language: Some("fr".into()), ..Default::default() };
        s.save(&p).unwrap();
        assert_eq!(Settings::load(&p), s);
        std::fs::write(&p, "{ half").unwrap();
        assert_eq!(Settings::load(&p), Settings::default());
        assert!(d.0.join("settings.damaged").exists());
    }
}
