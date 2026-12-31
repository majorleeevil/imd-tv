//! What a playlist source gives, before it is stored. Names are 1.5's: the database, backups and sync hold them.

/// An enum kept by name. An unknown name (a newer version's) reads as the first one where a default is needed.
macro_rules! named {
    ($(#[$m:meta])* $name:ident { $first:ident = $fs:literal $(, $v:ident = $s:literal)* $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name { #[default] $first $(, $v)* }
        impl $name {
            pub const ALL: &[Self] = &[Self::$first $(, Self::$v)*];
            pub fn name(self) -> &'static str { match self { Self::$first => $fs $(, Self::$v => $s)* } }
            pub fn parse(s: &str) -> Option<Self> { Self::ALL.iter().copied().find(|v| v.name() == s) }
        }
        impl rusqlite::ToSql for $name {
            fn to_sql(&self, a: rusqlite::types::Assign) -> rusqlite::Result<()> { self.name().to_sql(a) }
        }
        impl rusqlite::types::FromSql for $name {
            fn column_result(v: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> { Ok(Self::parse(v.as_str()?).unwrap_or_default()) }
        }
        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> { s.serialize_str(self.name()) }
        }
        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
                Ok(<Option<String> as serde::Deserialize>::deserialize(d)?.and_then(|s| Self::parse(&s)).unwrap_or_default())
            }
        }
    };
}
pub(crate) use named;

named!(Kind { Live = "LIVE", Movie = "MOVIE", Series = "SERIES" });
named!(StreamFormat { Ts = "TS", Hls = "HLS" });
named!(ProviderType {
    Xtream = "XTREAM", M3u = "M3U", Dispatcharr = "DISPATCHARR", Stalker = "STALKER",
    // Not in the first release: known by name so a backup or a TV box can say which were left out.
    Plex = "PLEX", Jellyfin = "JELLYFIN", Stremio = "STREMIO", Emby = "EMBY", Smb = "SMB",
});
named!(SortBy { Playlist = "PLAYLIST", Az = "AZ", Number = "NUMBER", Manual = "MANUAL" });
named!(GroupPlacement { Normal = "NORMAL", Top = "TOP", Bottom = "BOTTOM" });
named!(NameRuleType { Builtin = "BUILTIN", FindReplace = "FIND_REPLACE", Regex = "REGEX" });

impl ProviderType {
    /// Playlist types this app can load.
    pub fn supported(self) -> bool { matches!(self, Self::Xtream | Self::M3u | Self::Dispatcharr | Self::Stalker) }
}

/// [`crate::db::rows::EpgSourceRow::origin`]: the playlist's or the user's address, or an open-source guide file the app manages.
pub const ORIGIN_PLAYLIST: &str = "PLAYLIST";
pub const ORIGIN_EPGSHARE: &str = "EPGSHARE";

#[derive(Clone, Debug, PartialEq)]
pub struct Category { pub remote_id: String, pub name: String, pub kind: Kind }

/// A channel's DRM as the playlist gave it (Kodi `license_type` / `license_key`).
#[derive(Clone, Debug, PartialEq)]
pub struct Drm { pub r#type: String, pub key: Option<String> }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Channel {
    pub remote_id: String,
    pub category_remote_id: Option<String>,
    pub name: String,
    pub logo: Option<String>,
    pub number: Option<i64>,
    pub tvg_id: Option<String>,
    pub stream_url: String,
    pub drm: Option<Drm>,
    /// Days of past programmes the provider keeps; none = no catch-up.
    pub archive_days: Option<i64>,
    /// M3U catch-up, packed "type|template".
    pub catchup_source: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Movie {
    pub remote_id: String,
    pub category_remote_id: Option<String>,
    pub name: String,
    pub poster: Option<String>,
    pub year: Option<i64>,
    pub rating: Option<f64>,
    pub stream_url: Option<String>,
    /// When the provider added it (epoch ms); none = it doesn't say.
    pub added: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Series {
    pub remote_id: String,
    pub category_remote_id: Option<String>,
    pub name: String,
    pub poster: Option<String>,
    pub year: Option<i64>,
    pub rating: Option<f64>,
    pub added: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Episode {
    pub remote_id: String,
    pub season: i64,
    pub number: i64,
    pub title: String,
    pub plot: Option<String>,
    pub thumb: Option<String>,
    pub duration_secs: Option<i64>,
    pub stream_url: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SeriesDetail {
    pub series: Series,
    pub backdrop: Option<String>,
    pub plot: Option<String>,
    pub genre: Option<String>,
    pub episodes: Vec<Episode>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MovieDetail {
    pub movie: Movie,
    pub backdrop: Option<String>,
    pub plot: Option<String>,
    pub genre: Option<String>,
    pub director: Option<String>,
    pub cast: Option<String>,
    pub duration_secs: Option<i64>,
    /// Picture height, when the provider gives one.
    pub height: Option<i64>,
}
