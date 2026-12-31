//! The backup file, under 1.5's names and defaults. This app reads it; the sync snapshot holds one too.
//! A field without a default is one 1.5 requires: without it the whole file is unreadable.
use crate::{Error, Result, model::ProviderType, secrets::has_login_placeholders};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::fmt;

pub const BACKUP_VERSION: i64 = 1;

const UNREADABLE: &str = "Not a readable backup file";

fn version() -> i64 { BACKUP_VERSION }
fn yes() -> bool { true }
fn normal() -> String { "NORMAL".into() }
/// For a field 1.5 requires although it may be null.
fn required<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<String>, D::Error> { Option::deserialize(d) }

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Backup {
    #[serde(default = "version")] pub version: i64,
    pub playlists: Vec<BPlaylist>,
    /// Exactly what the file named, for [`crate::settings::Settings::from_json`].
    pub settings: Map<String, Value>,
    #[serde(default)] pub cross_merges: Vec<BCrossMerge>,
    /// Places in `playlists` in the user's order; empty = never changed.
    #[serde(default)] pub playlist_order: Vec<i64>,
}

impl Backup {
    /// The version is read before the body, so a newer file is named as such even when its shape has changed.
    pub fn parse(bytes: &[u8]) -> Result<Backup> {
        let unreadable = || Error::data(UNREADABLE);
        let tree: Map<String, Value> = serde_json::from_slice(bytes).map_err(|_| unreadable())?;
        let version = tree.get("version").and_then(|v| v.as_i64().or_else(|| v.as_str()?.parse().ok())).ok_or_else(unreadable)?;
        if version > BACKUP_VERSION { return Err(Error::data("This backup was made by a newer version of the app")); }
        serde_json::from_value(Value::Object(tree)).map_err(|_| unreadable())
    }
}

/// `member` of playlist number `from` plays through `head` of playlist number `to`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BCrossMerge { pub from: i64, pub member: String, pub to: i64, pub head: String }

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BPlaylist {
    pub name: String,
    /// [`ProviderType`]'s name; kept as text so one this app doesn't know can be named as skipped.
    pub r#type: String,
    pub url: String,
    #[serde(deserialize_with = "required")] pub user_agent: Option<String>,
    pub stream_format: String,
    pub name_strip: String,
    pub epg_sources: Vec<BEpgSource>,
    pub categories: Vec<BCategory>,
    pub groups: Vec<BGroup>,
    pub favourites: Vec<BFavourite>,
    #[serde(default)] pub category_strip: String,
    #[serde(default)] pub progress: Vec<BProgress>,
    #[serde(default)] pub channel_order: Vec<BChannelOrder>,
    /// Kinds the playlist doesn't load.
    #[serde(default)] pub content_off: String,
    #[serde(default = "yes")] pub enabled: bool,
    #[serde(default)] pub channel_numbers: Vec<BChannelNumber>,
    #[serde(default)] pub locked_channels: Vec<String>,
    #[serde(default)] pub moved_channels: Vec<BMove>,
    #[serde(default)] pub hidden_channels: Vec<String>,
    #[serde(default)] pub channel_edits: Vec<BChannelEdit>,
    #[serde(default)] pub merges: Vec<BMerge>,
    #[serde(default = "yes")] pub merge_on: bool,
    #[serde(default)] pub catch_up_offset_minutes: i64,
    #[serde(default)] pub guide_links: Vec<BGuideLink>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub password: Option<String>,
}

impl BPlaylist {
    /// Xtream and Stalker always; M3U when its saved address had its login taken out.
    pub fn needs_login(&self) -> bool {
        self.username.is_none() && match ProviderType::parse(&self.r#type) {
            Some(ProviderType::Xtream | ProviderType::Stalker) => true,
            Some(ProviderType::M3u) => has_login_placeholders(&self.url),
            _ => false,
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BChannelEdit {
    pub channel: String,
    #[serde(default)] pub name: Option<String>,
    #[serde(default)] pub offset_minutes: Option<i64>,
    #[serde(default)] pub logo: Option<String>,
}

/// A guide picked or removed by hand: `source` = its address, or "own:N" for the playlist's own guide N; `xmltv_id` "" = no guide.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BGuideLink { pub channel: String, pub source: String, pub xmltv_id: String }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BMerge { pub member: String, pub head: String }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BMove { pub channel: String, pub category: String }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BChannelNumber { pub channel: String, pub number: i64 }

/// `url` none = the playlist's own guide, whose address carries the login.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BEpgSource {
    #[serde(deserialize_with = "required")] pub url: Option<String>,
    #[serde(deserialize_with = "required")] pub name: Option<String>,
    pub priority: i64,
    pub offset_minutes: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BCategory {
    pub kind: String,
    pub remote_id: String,
    pub hidden: bool,
    pub sort_order: i64,
    pub pinned: bool,
    #[serde(default)] pub sort_by: Option<String>,
    #[serde(default)] pub parental_lock: bool,
    #[serde(default)] pub custom_name: Option<String>,
}

/// `channels` are channel remote ids in group order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BGroup {
    pub name: String,
    pub sort_order: i64,
    pub channels: Vec<String>,
    #[serde(default = "normal")] pub placement: String,
    #[serde(default)] pub sort_by: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BFavourite { pub kind: String, pub remote_id: String }

/// `category` is a live category's remote id; `channels` the placed channels in order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BChannelOrder { pub category: String, pub channels: Vec<String> }

/// Where a movie or an episode was left; `episode` is "" for a movie.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BProgress { pub kind: String, pub remote_id: String, pub episode: String, pub position_ms: i64, pub duration_ms: i64, pub updated_at: i64, pub completed: bool }

// Addresses can carry a login, so printing leaves them out.
impl fmt::Debug for Backup {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Backup").field("version", &self.version).field("playlists", &self.playlists).field("settings", &self.settings.keys().collect::<Vec<_>>()).finish_non_exhaustive()
    }
}
impl fmt::Debug for BPlaylist {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.debug_struct("BPlaylist").field("name", &self.name).field("type", &self.r#type).finish_non_exhaustive() }
}
impl fmt::Debug for BEpgSource {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.debug_struct("BEpgSource").field("name", &self.name).field("priority", &self.priority).finish_non_exhaustive() }
}
impl fmt::Debug for BGuideLink {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.debug_struct("BGuideLink").field("channel", &self.channel).field("xmltv_id", &self.xmltv_id).finish_non_exhaustive() }
}
impl fmt::Debug for BChannelEdit {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.debug_struct("BChannelEdit").field("channel", &self.channel).field("name", &self.name).finish_non_exhaustive() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{GuideKind, Settings};

    fn parse(s: &str) -> crate::Result<Backup> { Backup::parse(s.as_bytes()) }
    fn with_settings(s: &str) -> Backup { parse(&format!(r#"{{"version":1,"playlists":[],"settings":{s}}}"#)).unwrap() }
    fn restored(s: &str, now: &Settings) -> Settings { Settings::from_json(&with_settings(s).settings, now) }
    const OLD: &str = r#"{"name":"P","type":"XTREAM","url":"http://h","userAgent":null,"streamFormat":"TS","nameStrip":"","epgSources":[],"categories":[],"groups":[],"favourites":[]}"#;
    fn playlist(json: &str) -> crate::Result<Backup> { parse(&format!(r#"{{"version":1,"playlists":[{json}],"settings":{{}}}}"#)) }

    #[test] fn old_backup_without_newer_fields_reads_with_the_defaults() {
        let b = playlist(OLD).unwrap();
        let p = &b.playlists[0];
        assert!(p.progress.is_empty() && p.channel_order.is_empty() && p.guide_links.is_empty() && b.cross_merges.is_empty() && b.playlist_order.is_empty());
        assert!(p.enabled && p.merge_on);
        assert_eq!((p.catch_up_offset_minutes, p.category_strip.as_str(), p.content_off.as_str()), (0, "", ""));
        assert_eq!((p.username.as_ref(), p.password.as_ref()), (None, None));
    }
    #[test] fn json_names_are_1_5s() {
        let s = r#"{"version":1,"playlists":[{"name":"P","type":"NEW_KIND","url":"http://h","userAgent":"UA","streamFormat":"DASH","nameStrip":"UK|",
          "epgSources":[{"url":null,"name":null,"priority":1,"offsetMinutes":60}],
          "categories":[{"kind":"LIVE","remoteId":"5","hidden":true,"sortOrder":2,"pinned":false,"sortBy":"AZ","parentalLock":true,"customName":"Mine"}],
          "groups":[{"name":"G","sortOrder":0,"channels":["1"]}],"favourites":[{"kind":"LIVE","remoteId":"2"}],"categoryStrip":"X",
          "progress":[{"kind":"SERIES","remoteId":"s1","episode":"e1","positionMs":5,"durationMs":6,"updatedAt":7,"completed":true}],
          "channelOrder":[{"category":"5","channels":["2","1"]}],"contentOff":"MOVIE","enabled":false,"channelNumbers":[{"channel":"1","number":9}],
          "lockedChannels":["1"],"movedChannels":[{"channel":"1","category":"6"}],"hiddenChannels":["2"],
          "channelEdits":[{"channel":"1","name":"BBC","offsetMinutes":30,"logo":"http://l"}],"merges":[{"member":"3","head":"1"}],"mergeOn":false,
          "catchUpOffsetMinutes":-60,"guideLinks":[{"channel":"1","source":"own:0","xmltvId":""}],"username":"al","password":"pw","later":1}],
          "settings":{"theme":"TELETEXT"},"crossMerges":[{"from":0,"member":"1","to":1,"head":"2"}],"playlistOrder":[1,0],"later":{}}"#;
        let b = parse(s).unwrap();
        // Written again it is the same file, with the defaults filled in and the unknown keys gone.
        let mut want: serde_json::Value = serde_json::from_str(s).unwrap();
        want.as_object_mut().unwrap().remove("later");
        want["playlists"][0].as_object_mut().unwrap().remove("later");
        want["playlists"][0]["groups"][0]["placement"] = "NORMAL".into();
        want["playlists"][0]["groups"][0]["sortBy"] = serde_json::Value::Null;
        assert_eq!(serde_json::to_value(&b).unwrap(), want);
        assert_eq!(b.playlists[0].r#type, "NEW_KIND");
    }
    #[test] fn a_login_that_was_not_saved_is_left_out() {
        let v = serde_json::to_value(playlist(OLD).unwrap()).unwrap();
        assert!(v["playlists"][0].get("username").is_none() && v["playlists"][0].get("password").is_none());
    }
    #[test] fn newer_version_rejected() {
        // The shape may have changed, so only the version is looked at.
        let e = parse(r#"{"version":2,"playlists":{},"settings":[]}"#).unwrap_err();
        assert_eq!(e.to_string(), "This backup was made by a newer version of the app");
    }
    #[test] fn garbage_rejected() {
        for s in ["not json {", r#"{"hello":1}"#, "[1]", "", r#"{"version":1}"#, r#"{"version":1,"playlists":[],"settings":null}"#] {
            assert_eq!(parse(s).unwrap_err().to_string(), "Not a readable backup file", "{s}");
        }
    }
    #[test] fn one_unreadable_playlist_fails_the_file_as_in_1_5() {
        for bad in [r#"{"name":"P"}"#.to_string(), OLD.replace(r#""userAgent":null,"#, ""), OLD.replace(r#""name":"P""#, r#""name":null"#)] {
            assert_eq!(playlist(&format!("{OLD},{bad}")).unwrap_err().to_string(), "Not a readable backup file", "{bad}");
        }
    }
    #[test] fn which_playlists_need_a_login() {
        let need = |kind: &str, url: &str| playlist(&OLD.replace("XTREAM", kind).replace("http://h", url)).unwrap().playlists[0].needs_login();
        assert!(need("XTREAM", "http://h") && need("STALKER", "http://h"));
        assert!(need("M3U", "http://h/get.php?username=~iptvu~&password=~iptvp~"));
        assert!(!need("M3U", "http://h/list.m3u") && !need("DISPATCHARR", "http://h"));
        assert!(!playlist(&OLD.replace(r#""name":"P""#, r#""name":"P","username":"al""#)).unwrap().playlists[0].needs_login());
    }
    #[test] fn printing_shows_no_login() {
        let s = OLD.replace("http://h", "http://h/SECRET1/x").replace(r#""epgSources":[]"#, r#""epgSources":[{"url":"http://SECRET2","name":null,"priority":0,"offsetMinutes":0}]"#)
            .replace(r#""favourites":[]"#, r#""favourites":[],"username":"SECRET3","password":"SECRET4","guideLinks":[{"channel":"1","source":"http://SECRET5","xmltvId":"a"}],"channelEdits":[{"channel":"1","logo":"http://SECRET6"}]"#);
        let b = parse(&format!(r#"{{"version":1,"playlists":[{s}],"settings":{{"smbUser":"SECRET7"}}}}"#)).unwrap();
        let p = &b.playlists[0];
        for d in [format!("{b:?}"), format!("{p:?}"), format!("{:?}", p.epg_sources), format!("{:?}", p.guide_links), format!("{:?}", p.channel_edits)] { assert!(!d.contains("SECRET"), "{d}"); }
    }

    // The settings of a backup, read by Settings::from_json.
    #[test] fn old_backup_without_settings_keeps_this_computers() {
        let now = Settings { show_category_counts: false, ..Default::default() };
        assert_eq!(restored("{}", &now), now);
    }
    #[test] fn typed_settings_survive_a_backup() {
        let s = restored(r#"{"logoCountries":["spain"],"skipForwardS":10,"skipBackS":5,"showCategoryCounts":false,"showCatchUpCategory":false,"guideKinds":["OPEN_SOURCE","PLAYLIST"]}"#, &Settings::default());
        assert_eq!((s.logo_countries, s.skip_forward_s, s.skip_back_s, s.show_category_counts, s.show_catch_up_category), (Some(vec!["spain".into()]), 10, 5, false, false));
        assert_eq!(s.guide_kinds, [GuideKind::OpenSource, GuideKind::Playlist]);
    }
    #[test] fn old_guide_order_gains_your_sources() {
        let now = Settings { guide_kinds: vec![GuideKind::OpenSource], ..Default::default() };
        assert_eq!(restored(r#"{"guideOrder":["PLAYLIST","OPEN_SOURCE"]}"#, &now).guide_kinds, [GuideKind::Playlist, GuideKind::User, GuideKind::OpenSource]);
    }
    #[test] fn a_setting_the_file_does_not_name_stays() {
        let now = Settings { groups_above_playlists: true, info_bar_sec: 30, playlist_update_hours: 48, ..Default::default() };
        let s = restored(r#"{"confirmExit":false,"playlistUpdateHours":6}"#, &now);
        assert_eq!((s.groups_above_playlists, s.info_bar_sec, s.playlist_update_hours), (true, 30, 6));
        assert_eq!(s.other["confirmExit"], false);
    }
}
