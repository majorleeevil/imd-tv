//! One struct per table, read by column name. Made from 1.5's database description.
use crate::model::*;

macro_rules! row {
    ($name:ident, $table:literal { $($f:ident: $t:ty = $c:literal,)+ }) => {
        #[derive(Clone, Debug, Default, PartialEq)]
        pub struct $name { $(pub $f: $t,)+ }
        impl $name {
            pub const TABLE: &str = $table;
            pub fn from_row(r: &rusqlite::Row) -> rusqlite::Result<Self> { Ok(Self { $($f: r.get($c)?,)+ }) }
            /// Adds the row, or replaces the one with its key. An `id` of 0 gets a new one. Gives the row id.
            pub fn insert(&self, c: &rusqlite::Connection) -> rusqlite::Result<i64> {
                let (mut names, mut values): (Vec<&str>, Vec<&dyn rusqlite::ToSql>) = Default::default();
                $(if !($c == "id" && crate::db::is_zero(&self.$f)) { names.push($c); values.push(&self.$f); })+
                let marks = vec!["?"; names.len()].join(",");
                // Not INSERT OR REPLACE: that deletes the old row first, and with it everything that refers to it.
                let sets: Vec<String> = names.iter().map(|n| format!("{n}=excluded.{n}")).collect();
                let mut q = c.prepare_cached(&format!("INSERT INTO {}({}) VALUES({marks}) ON CONFLICT DO UPDATE SET {} RETURNING rowid", $table, names.join(","), sets.join(",")))?;
                q.query_row(&values[..], |r| r.get(0))
            }
        }
    };
}

row! { ProviderRow, "provider" {
    id: i64 = "id",
    name: String = "name",
    r#type: ProviderType = "type",
    url: String = "url",
    username: Option<String> = "username",
    password: Option<String> = "password",
    user_agent: Option<String> = "userAgent",
    stream_format: StreamFormat = "streamFormat",
    epg_override_urls: String = "epgOverrideUrls",
    last_sync: Option<i64> = "lastSync",
    name_strip: String = "nameStrip",
    category_strip: String = "categoryStrip",
    max_connections: Option<i64> = "maxConnections",
    content_off: String = "contentOff",
    enabled: bool = "enabled",
    merge_on: bool = "mergeOn",
    skip_libraries: String = "skipLibraries",
    catch_up_offset_minutes: i64 = "catchUpOffsetMinutes",
} }

row! { CategoryRow, "category" {
    id: i64 = "id",
    provider_id: i64 = "providerId",
    kind: Kind = "kind",
    remote_id: String = "remoteId",
    name: String = "name",
    sort_order: i64 = "sortOrder",
    hidden: bool = "hidden",
    locked: bool = "locked",
    pinned: bool = "pinned",
    country: Option<String> = "country",
    sort_by: SortBy = "sortBy",
    parental_lock: bool = "parentalLock",
    custom_name: Option<String> = "customName",
} }

row! { ChannelRow, "channel" {
    id: i64 = "id",
    provider_id: i64 = "providerId",
    category_id: Option<i64> = "categoryId",
    remote_id: String = "remoteId",
    name: String = "name",
    custom_name: Option<String> = "customName",
    logo: Option<String> = "logo",
    custom_logo: Option<String> = "customLogo",
    number: Option<i64> = "number",
    custom_number: Option<i64> = "customNumber",
    hidden: bool = "hidden",
    tvg_id: Option<String> = "tvgId",
    epg_channel_id: Option<String> = "epgChannelId",
    epg_offset_minutes: Option<i64> = "epgOffsetMinutes",
    stream_url: String = "streamUrl",
    pack_logo: Option<String> = "packLogo",
    builtin_logo: Option<String> = "builtinLogo",
    epg_logo: Option<String> = "epgLogo",
    drm_type: Option<String> = "drmType",
    drm_key: Option<String> = "drmKey",
    sort_order: Option<i64> = "sortOrder",
    archive_days: Option<i64> = "archiveDays",
    catchup_source: Option<String> = "catchupSource",
    merged_into: Option<i64> = "mergedInto",
    merged_auto: bool = "mergedAuto",
    merge_head: bool = "mergeHead",
    parental_lock: bool = "parentalLock",
    moved_from: Option<i64> = "movedFrom",
} }

row! { MovieRow, "movie" {
    id: i64 = "id",
    provider_id: i64 = "providerId",
    category_id: Option<i64> = "categoryId",
    remote_id: String = "remoteId",
    name: String = "name",
    poster: Option<String> = "poster",
    year: Option<i64> = "year",
    rating: Option<f64> = "rating",
    stream_url: Option<String> = "streamUrl",
    added_at: i64 = "addedAt",
    backdrop: Option<String> = "backdrop",
    plot: Option<String> = "plot",
    genre: Option<String> = "genre",
    director: Option<String> = "director",
    cast: Option<String> = "cast",
    duration_secs: Option<i64> = "durationSecs",
} }

row! { SeriesRow, "series" {
    id: i64 = "id",
    provider_id: i64 = "providerId",
    category_id: Option<i64> = "categoryId",
    remote_id: String = "remoteId",
    name: String = "name",
    poster: Option<String> = "poster",
    year: Option<i64> = "year",
    rating: Option<f64> = "rating",
    added_at: i64 = "addedAt",
    backdrop: Option<String> = "backdrop",
    plot: Option<String> = "plot",
    genre: Option<String> = "genre",
} }

row! { EpisodeRow, "episode" {
    id: i64 = "id",
    series_id: i64 = "seriesId",
    remote_id: String = "remoteId",
    season: i64 = "season",
    number: i64 = "number",
    title: String = "title",
    plot: Option<String> = "plot",
    thumb: Option<String> = "thumb",
    duration_secs: Option<i64> = "durationSecs",
    stream_url: String = "streamUrl",
} }

row! { EpgSourceRow, "epg_source" {
    id: i64 = "id",
    provider_id: i64 = "providerId",
    url: String = "url",
    priority: i64 = "priority",
    offset_minutes: i64 = "offsetMinutes",
    last_fetched: Option<i64> = "lastFetched",
    name: Option<String> = "name",
    last_status: Option<String> = "lastStatus",
    origin: String = "origin",
    generation: i64 = "gen",
} }

row! { EpgChannelRow, "epg_channel" {
    source_id: i64 = "sourceId",
    xmltv_id: String = "xmltvId",
    display_name: String = "displayName",
    normalised_name: String = "normalisedName",
    icon: Option<String> = "icon",
    genre: Option<String> = "genre",
} }

row! { ProgrammeRow, "programme" {
    id: i64 = "id",
    source_id: i64 = "sourceId",
    epg_channel_key: String = "epgChannelKey",
    start: i64 = "start",
    stop: i64 = "stop",
    title: String = "title",
    desc: Option<String> = "desc",
    episode_num: Option<String> = "episodeNum",
    icon: Option<String> = "icon",
    generation: i64 = "gen",
    age_rating: Option<i64> = "ageRating",
} }

row! { EpgLinkRow, "epg_link" {
    channel_id: i64 = "channelId",
    source_id: i64 = "sourceId",
    xmltv_id: String = "xmltvId",
    manual: bool = "manual",
    fill_source_id: Option<i64> = "fillSourceId",
    fill_xmltv_id: Option<String> = "fillXmltvId",
} }

row! { NameRuleRow, "name_rule" {
    id: i64 = "id",
    provider_id: i64 = "providerId",
    rule_order: i64 = "ruleOrder",
    enabled: bool = "enabled",
    r#type: NameRuleType = "type",
    pattern: String = "pattern",
    replacement: Option<String> = "replacement",
} }

row! { HideRuleRow, "hide_rule" {
    id: i64 = "id",
    provider_id: i64 = "providerId",
    kind: Kind = "kind",
    regex: String = "regex",
} }

row! { FavouriteRow, "favourite" {
    provider_id: i64 = "providerId",
    kind: Kind = "kind",
    item_id: i64 = "itemId",
    added_at: i64 = "addedAt",
    sort_order: i64 = "sortOrder",
} }

row! { ProgressRow, "progress" {
    provider_id: i64 = "providerId",
    kind: Kind = "kind",
    item_id: i64 = "itemId",
    position_ms: i64 = "positionMs",
    duration_ms: i64 = "durationMs",
    updated_at: i64 = "updatedAt",
    completed: bool = "completed",
    episode: String = "episode",
} }

row! { RecentChannelRow, "recent_channel" {
    provider_id: i64 = "providerId",
    channel_id: i64 = "channelId",
    watched_at: i64 = "watchedAt",
} }

row! { ReminderRow, "reminder" {
    id: i64 = "id",
    channel_id: i64 = "channelId",
    programme_start: i64 = "programmeStart",
    title: String = "title",
} }

row! { RecordingRow, "recording" {
    id: i64 = "id",
    provider_id: i64 = "providerId",
    channel_id: Option<i64> = "channelId",
    channel_name: String = "channelName",
    channel_logo: Option<String> = "channelLogo",
    title: String = "title",
    description: Option<String> = "description",
    scheduled_start: i64 = "scheduledStart",
    scheduled_end: i64 = "scheduledEnd",
    programme_start: Option<i64> = "programmeStart",
    actual_start: Option<i64> = "actualStart",
    actual_end: Option<i64> = "actualEnd",
    status: crate::record::Status = "status",
    reason: Option<String> = "statusReason",
    location: Option<String> = "location",
    bytes: i64 = "bytes",
    position_ms: i64 = "positionMs",
    skip_asked: bool = "skipAsked",
    episode_num: Option<String> = "episodeNum",
    rule_id: Option<i64> = "ruleId",
    episode_key: Option<String> = "episodeKey",
    server_id: Option<i64> = "serverId",
    vod_url: Option<String> = "vodUrl",
} }

row! { RecordRuleRow, "record_rule" {
    id: i64 = "id",
    provider_id: i64 = "providerId",
    text: String = "text",
    keyword: bool = "keyword",
    channel_id: Option<i64> = "channelId",
    any_channel: bool = "anyChannel",
    category_ids: String = "categoryIds",
    server: bool = "server",
} }

row! { CustomGroupRow, "custom_group" {
    id: i64 = "id",
    provider_id: i64 = "providerId",
    name: String = "name",
    sort_order: i64 = "sortOrder",
    placement: GroupPlacement = "placement",
    sort_by: SortBy = "sortBy",
} }

row! { CustomGroupChannelRow, "custom_group_channel" {
    group_id: i64 = "groupId",
    channel_id: i64 = "channelId",
    sort_order: i64 = "sortOrder",
} }
