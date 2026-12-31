//! The zone catch-up start times are written in.
use chrono::{DateTime, FixedOffset, Local, NaiveDateTime, Offset, TimeZone};
use chrono_tz::Tz;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zone {
    /// This computer's, for a server that doesn't say.
    Local,
    Named(Tz),
    Fixed(FixedOffset),
}

impl Zone {
    pub fn offset(&self, utc_ms: i64) -> FixedOffset {
        let t = DateTime::from_timestamp_millis(utc_ms).unwrap_or_default().naive_utc();
        match self {
            Self::Local => Local.offset_from_utc_datetime(&t),
            Self::Named(z) => z.offset_from_utc_datetime(&t).fix(),
            Self::Fixed(f) => *f,
        }
    }
}

/// Panels often name one zone and keep their clock in another (a UK provider said Europe/London, its archive ran an hour
/// ahead): `time_now` (the panel's local clock) against `timestamp_now` (Unix s) gives the real offset. The named zone is
/// kept when it agrees (it knows summer time for past days), else a fixed offset.
pub fn server_zone(name: Option<&str>, time_now: Option<&str>, timestamp_now: Option<i64>) -> Option<Zone> {
    let named = name.and_then(|n| n.parse::<Tz>().ok()).map(Zone::Named);
    let local = time_now.and_then(|t| NaiveDateTime::parse_and_remainder(t, "%Y-%m-%d %H:%M:%S").ok()).map(|t| t.0.and_utc().timestamp_millis());
    let (Some(local), Some(at)) = (local, timestamp_now.map(|t| t.saturating_mul(1000))) else { return named };
    let offset = ((local.saturating_sub(at) as f64 / 900_000.0 + 0.5).floor() as i32).saturating_mul(900_000) / 1000; // to the quarter hour
    if let Some(z) = named && z.offset(at).local_minus_utc() == offset { return named; }
    Some(Zone::Fixed(FixedOffset::east_opt(offset).unwrap_or_else(|| FixedOffset::east_opt(0).unwrap())))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUMMER: i64 = 1_751_364_000; // 2025-07-01 10:00 UTC
    fn hours(z: Option<Zone>, at: i64) -> i32 { z.unwrap().offset(at * 1000).local_minus_utc() / 3600 }

    #[test] fn the_clock_beats_a_wrong_name() {
        let right = server_zone(Some("Europe/London"), Some("2025-07-01 11:00:07"), Some(SUMMER));
        assert_eq!(right, Some(Zone::Named(chrono_tz::Europe::London)));
        let wrong = server_zone(Some("Europe/London"), Some("2025-07-01 12:00:00"), Some(SUMMER));
        assert_eq!((hours(wrong, SUMMER), hours(wrong, SUMMER + 180 * 86_400)), (2, 2));
        assert_eq!(hours(server_zone(None, Some("2025-07-01 07:00:00"), Some(SUMMER)), SUMMER), -3);
    }
    #[test] fn without_a_clock_the_name_is_all_there_is() {
        assert_eq!(server_zone(Some("Europe/London"), Some("soon"), Some(SUMMER)), Some(Zone::Named(chrono_tz::Europe::London)));
        assert_eq!(server_zone(Some("Mars/Base"), None, None), None);
    }
}
