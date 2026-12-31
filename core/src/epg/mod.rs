pub mod guide;
pub mod importer;
pub mod matcher;
pub mod share;
pub mod siblings;
pub mod status;
pub mod xmltv;

/// Rows for the guide's tests.
#[cfg(test)]
pub(crate) mod testing {
    use crate::{db::{Db, rows::*, test_db, tempfile_dir::Dir}, model::*};

    pub fn setup() -> (Dir, Db, i64) {
        let (d, db) = test_db();
        let p = provider(&db, "http://h/list");
        (d, db, p)
    }
    pub fn provider(db: &Db, url: &str) -> i64 { db.save_provider(&ProviderRow { name: "P".into(), url: url.into(), r#type: ProviderType::M3u, enabled: true, ..Default::default() }).unwrap() }
    pub fn source(db: &Db, p: i64, url: &str, priority: i64, origin: &str) -> i64 { db.save_epg_source(&EpgSourceRow { provider_id: p, url: url.into(), priority, origin: origin.into(), ..Default::default() }).unwrap() }
    pub fn add(db: &Db, c: ChannelRow) -> i64 { db.tx(|t| c.insert(t)).unwrap() }
    pub fn row(p: i64, remote: &str, name: &str, tvg: Option<&str>) -> ChannelRow {
        ChannelRow { provider_id: p, remote_id: remote.into(), name: name.into(), tvg_id: tvg.map(Into::into), stream_url: format!("http://h/{remote}"), ..Default::default() }
    }
    pub fn channel(db: &Db, p: i64, remote: &str, name: &str, tvg: Option<&str>) -> i64 { add(db, row(p, remote, name, tvg)) }
    pub fn xmltv(db: &Db, source: i64, id: &str, names: &[&str]) {
        for n in names { db.tx(|c| EpgChannelRow { source_id: source, xmltv_id: id.into(), display_name: (*n).into(), normalised_name: n.to_lowercase(), ..Default::default() }.insert(c)).unwrap(); }
    }
    pub fn programme(db: &Db, source: i64, id: &str, start: i64, stop: i64, title: &str) {
        db.tx(|c| ProgrammeRow { source_id: source, epg_channel_key: format!("{source}|{id}"), start, stop, title: title.into(), ..Default::default() }.insert(c)).unwrap();
    }
    pub fn count(db: &Db, sql: &str) -> i64 { db.read(|c| c.query_row(sql, [], |r| r.get(0))).unwrap() }
}
