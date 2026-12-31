//! A guide's status line, time offsets, and clearing the guide.
use crate::{Error, Result, db::Db};
use chrono::{TimeZone, Utc};

/// Status after a good import, e.g. `OK · 12:04 · 229k programmes`. Keep the leading "OK": errors are told apart by it.
pub fn ok_status<Z: TimeZone>(at: i64, programmes: usize, zone: &Z) -> String where Z::Offset: std::fmt::Display {
    let time = Utc.timestamp_millis_opt(at).single().map_or_else(String::new, |t| t.with_timezone(zone).format("%H:%M").to_string());
    let n = if programmes < 1000 { programmes.to_string() } else { format!("{}k", programmes / 1000) };
    format!("OK · {time} · {n} programmes")
}

pub fn error_status(e: &Error) -> String { e.to_string().chars().take(120).collect() }

/// `+1:30`, `-0:15`, `0:00`.
pub fn format_offset(minutes: i64) -> String {
    let sign = match minutes.signum() { 1 => "+", -1 => "-", _ => "" };
    let m = minutes.abs();
    format!("{sign}{}:{:02}", m / 60, m % 60)
}

/// −12:00 to +12:00 in 15-minute steps.
pub fn offset_steps() -> impl Iterator<Item = i64> { (-720..=720).step_by(15) }

/// An offset from the sign and the typed hours and minutes (blank = 0); none if the minutes pass 59 or it passes ±12 hours.
pub fn offset_of(minus: bool, hours: &str, minutes: &str) -> Option<i64> {
    let read = |s: &str| if s.trim().is_empty() { Some(0) } else { s.parse::<i32>().ok() };
    let (h, m) = (read(hours)?, read(minutes).filter(|&m| m < 60)?);
    let total = (i64::from(h) * 60 + i64::from(m)) * if minus { -1 } else { 1 };
    (total.abs() <= 720).then_some(total)
}

/// Clear guide data: programmes, guide channels and automatic links go; manual links stay.
pub fn clear_guide(db: &Db) -> Result<()> {
    db.tx(|c| c.execute_batch("DELETE FROM programme; DELETE FROM epg_channel; DELETE FROM epg_link WHERE manual = 0; UPDATE epg_source SET lastStatus = NULL, lastFetched = NULL"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::rows::*, epg::testing::*};
    use chrono::TimeZone;

    fn at() -> i64 { chrono_tz::Europe::London.with_ymd_and_hms(2026, 11, 10, 12, 4, 0).unwrap().timestamp_millis() }

    #[test] fn ok_status_formats() {
        assert_eq!(ok_status(at(), 229_097, &chrono_tz::Europe::London), "OK · 12:04 · 229k programmes");
        assert_eq!(ok_status(at(), 512, &chrono_tz::Europe::London), "OK · 12:04 · 512 programmes");
    }
    #[test] fn error_status_truncates() {
        assert_eq!(error_status(&crate::Error::Http(404)), "The server answered with error 404");
        assert_eq!(error_status(&crate::Error::data("x".repeat(500))).len(), 120);
    }
    #[test] fn offset_format_and_steps() {
        assert_eq!([format_offset(90), format_offset(-15), format_offset(0), format_offset(-720)], ["+1:30", "-0:15", "0:00", "-12:00"]);
        assert_eq!(offset_steps().count(), 97);
    }
    #[test] fn clear_guide_keeps_manual_links() {
        let (_d, db, p) = setup();
        let s = db.save_epg_source(&EpgSourceRow { provider_id: p, url: "http://e/x.xml".into(), last_fetched: Some(5), last_status: Some("OK".into()), ..Default::default() }).unwrap();
        xmltv(&db, s, "a", &["A"]);
        programme(&db, s, "a", 0, 1, "t");
        let (c1, c2) = (channel(&db, p, "1", "One", None), channel(&db, p, "2", "Two", None));
        for (c, manual) in [(c1, true), (c2, false)] { db.tx(|t| EpgLinkRow { channel_id: c, source_id: s, xmltv_id: "a".into(), manual, ..Default::default() }.insert(t)).unwrap(); }

        clear_guide(&db).unwrap();

        assert_eq!((count(&db, "SELECT count(*) FROM programme"), count(&db, "SELECT count(*) FROM epg_channel")), (0, 0));
        assert_eq!(count(&db, "SELECT sum(channelId) FROM epg_link"), c1);
        let src = &db.epg_sources(p).unwrap()[0];
        assert_eq!((&src.last_status, src.last_fetched), (&None, None));
    }
    #[test] fn typed_offsets() {
        assert_eq!(offset_of(false, "1", ""), Some(60));
        assert_eq!(offset_of(true, "2", "30"), Some(-150));
        assert_eq!(offset_of(true, "", "45"), Some(-45));
        assert_eq!(offset_of(false, "", ""), Some(0));
        assert_eq!(offset_of(false, "12", "00"), Some(720));
        assert_eq!(offset_of(false, "12", "15"), None);
        assert_eq!(offset_of(true, "1", "75"), None);
    }
}
