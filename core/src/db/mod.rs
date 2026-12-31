pub mod rows;

use crate::{Result, model::*, secrets::{Login, Secrets, m3u_login}};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use rows::{EpgSourceRow, ProviderRow};
use std::{path::Path, sync::{Arc, Mutex, MutexGuard}, time::Duration};

const VERSION: i64 = 3;
/// Id lists are cut to this size in queries.
pub const CHUNK: usize = 900;

/// The app's database. One connection writes and another reads, so a long playlist update never holds up the screens.
pub struct Db { write: Mutex<Connection>, read: Mutex<Connection>, pub secrets: Arc<Secrets> }

fn lock(m: &Mutex<Connection>) -> MutexGuard<'_, Connection> { m.lock().unwrap_or_else(|e| e.into_inner()) }

fn connect(path: &Path, flags: OpenFlags) -> rusqlite::Result<Connection> {
    let c = Connection::open_with_flags(path, flags)?;
    c.busy_timeout(Duration::from_secs(30))?;
    c.pragma_update(None, "foreign_keys", true)?;
    c.set_prepared_statement_cache_capacity(64);
    Ok(c)
}

impl Db {
    pub fn open(path: &Path, secrets: Arc<Secrets>) -> Result<Self> {
        let mut write = connect(path, OpenFlags::default())?;
        write.pragma_update(None, "journal_mode", "WAL")?;
        write.pragma_update(None, "synchronous", "NORMAL")?;
        let version: i64 = write.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version < VERSION {
            let t = write.transaction()?;
            if version == 0 { t.execute_batch(include_str!("schema.sql"))?; }
            t.execute_batch(include_str!("added.sql"))?;
            t.pragma_update(None, "user_version", VERSION)?;
            t.commit()?;
        } else if version > VERSION {
            return Err(crate::Error::Db("it was made by a newer version of the app".into()));
        }
        let read = connect(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_URI)?;
        Ok(Self { write: Mutex::new(write), read: Mutex::new(read), secrets })
    }

    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> { Ok(f(&lock(&self.read))?) }

    /// All of `f`'s writes, or none of them. Keep it short: other writes wait for it.
    pub fn tx<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> {
        let mut c = lock(&self.write);
        // Taking the write lock at once: a transaction that reads first and writes later can fail half way.
        let t = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let v = f(&t)?;
        t.commit()?;
        Ok(v)
    }

    // Playlists go through here: their address, username and password are stored encrypted, and everything else sees plain values.

    pub fn providers(&self) -> Result<Vec<ProviderRow>> { Ok(self.read(|c| all(c, "SELECT * FROM provider ORDER BY name", [], ProviderRow::from_row))?.into_iter().map(|p| self.plain(p)).collect()) }
    pub fn provider(&self, id: i64) -> Result<Option<ProviderRow>> { Ok(self.read(|c| one(c, "SELECT * FROM provider WHERE id = ?", [id], ProviderRow::from_row))?.map(|p| self.plain(p))) }
    /// Adds (`id` 0) or changes a playlist.
    pub fn save_provider(&self, p: &ProviderRow) -> Result<i64> {
        let row = self.sealed(p)?;
        self.tx(|c| { let new = row.insert(c)?; Ok(if row.id == 0 { new } else { row.id }) })
    }
    /// `new` encrypted. A field that can't be read now, because the key store isn't there this time, came out blank: saved as blank
    /// again, what is stored stays.
    fn seal(&self, new: &str, stored: Option<&str>) -> Result<String> {
        if new.is_empty() && let Some(s) = stored && self.secrets.decrypt(s).is_none() { return Ok(s.into()); }
        self.secrets.encrypt(new)
    }
    /// As it is stored. The guide addresses typed with it can carry a login too.
    pub(crate) fn sealed(&self, p: &ProviderRow) -> Result<ProviderRow> {
        let old = if p.id == 0 { None } else { self.read(|c| one(c, "SELECT * FROM provider WHERE id = ?", [p.id], ProviderRow::from_row))? };
        let old = old.as_ref();
        let opt = |new: &Option<String>, stored: Option<&str>| -> Result<Option<String>> { match new { Some(v) => self.seal(v, stored).map(Some), None => Ok(Some(self.seal("", stored)?).filter(|v| !v.is_empty())) } };
        Ok(ProviderRow { url: self.seal(&p.url, old.map(|o| o.url.as_str()))?, username: opt(&p.username, old.and_then(|o| o.username.as_deref()))?, password: opt(&p.password, old.and_then(|o| o.password.as_deref()))?,
            epg_override_urls: self.seal(&p.epg_override_urls, old.map(|o| o.epg_override_urls.as_str()))?, ..p.clone() })
    }
    fn plain(&self, p: ProviderRow) -> ProviderRow {
        let s = &self.secrets;
        ProviderRow { url: s.decrypt(&p.url).unwrap_or_default(), username: p.username.as_deref().and_then(|v| s.decrypt(v)), password: p.password.as_deref().and_then(|v| s.decrypt(v)),
            epg_override_urls: s.decrypt(&p.epg_override_urls).unwrap_or_default(), ..p }
    }

    // Guide addresses are stored encrypted for the same reason.

    /// A playlist's guide files, in their order.
    pub fn epg_sources(&self, provider: i64) -> Result<Vec<EpgSourceRow>> {
        let l = self.read(|c| all(c, "SELECT * FROM epg_source WHERE providerId = ? ORDER BY priority, id", [provider], EpgSourceRow::from_row))?;
        Ok(l.into_iter().map(|e| EpgSourceRow { url: self.secrets.decrypt(&e.url).unwrap_or_default(), ..e }).collect())
    }
    pub(crate) fn sealed_source(&self, e: &EpgSourceRow) -> Result<EpgSourceRow> {
        let old = if e.id == 0 { None } else { self.read(|c| one(c, "SELECT url FROM epg_source WHERE id = ?", [e.id], |r| r.get::<_, String>(0)))? };
        Ok(EpgSourceRow { url: self.seal(&e.url, old.as_deref())?, ..e.clone() })
    }
    pub fn save_epg_source(&self, e: &EpgSourceRow) -> Result<i64> { let e = self.sealed_source(e)?; self.tx(|c| e.insert(c)) }

    /// Something the app remembers for itself.
    pub fn state(&self, key: &str) -> Result<Option<String>> { self.read(|c| one(c, "SELECT value FROM state WHERE key = ?", [key], |r| r.get(0))) }
    pub fn set_state(&self, key: &str, value: Option<&str>) -> Result<()> {
        self.tx(|c| match value { Some(v) => c.execute("INSERT INTO state VALUES(?, ?) ON CONFLICT DO UPDATE SET value = excluded.value", [key, v]), None => c.execute("DELETE FROM state WHERE key = ?", [key]) }).map(|_| ())
    }
    /// A key or sign-in for something outside the playlists, stored encrypted; none when it can't be read any more.
    pub fn secret(&self, key: &str) -> Option<String> { self.secrets.decrypt(&self.state(&format!("secret_{key}")).ok()??).filter(|v| !v.is_empty()) }
    /// Blank = forgotten.
    pub fn set_secret(&self, key: &str, value: &str) -> Result<()> { let v = self.secrets.encrypt(value)?; self.set_state(&format!("secret_{key}"), Some(v.as_str()).filter(|v| !v.is_empty())) }
}

impl ProviderRow {
    pub fn loads(&self, k: Kind) -> bool { !self.content_off.split(',').any(|x| x == k.name()) }
    /// Guide addresses typed with the playlist, one a line.
    pub fn guide_urls(&self) -> Vec<String> { self.epg_override_urls.lines().map(str::trim).filter(|l| !l.is_empty()).map(Into::into).collect() }
    /// The login its saved links hold stand-ins for.
    pub fn login(&self) -> Option<Login> {
        match self.r#type {
            ProviderType::Xtream => Some(Login::new(self.username.clone()?, self.password.clone()?)),
            ProviderType::M3u => m3u_login(&self.url),
            ProviderType::Plex | ProviderType::Jellyfin | ProviderType::Emby => Some(Login::new(self.username.clone().unwrap_or_default(), self.password.clone()?)),
            _ => None,
        }
    }
}

pub fn all<T>(c: &Connection, sql: &str, p: impl rusqlite::Params, f: impl FnMut(&rusqlite::Row) -> rusqlite::Result<T>) -> rusqlite::Result<Vec<T>> {
    c.prepare_cached(sql)?.query_map(p, f)?.collect()
}
pub fn one<T>(c: &Connection, sql: &str, p: impl rusqlite::Params, f: impl FnOnce(&rusqlite::Row) -> rusqlite::Result<T>) -> rusqlite::Result<Option<T>> {
    use rusqlite::OptionalExtension;
    c.prepare_cached(sql)?.query_row(p, f).optional()
}
/// "?,?,?" for a list of `n` values.
pub fn marks(n: usize) -> String { vec!["?"; n].join(",") }
/// Runs `sql`, which holds `{}` where a list of ids goes, over any number of ids. Gives the number of rows changed.
pub fn each_ids(c: &Connection, sql: &str, ids: &[i64]) -> rusqlite::Result<usize> {
    let mut n = 0;
    for l in ids.chunks(CHUNK) { n += c.execute(&sql.replace("{}", &marks(l.len())), rusqlite::params_from_iter(l))?; }
    Ok(n)
}

pub(crate) fn is_zero(v: &dyn std::any::Any) -> bool { v.downcast_ref::<i64>() == Some(&0) }

/// A database in its own folder, for tests. The folder goes when the first value is dropped.
#[doc(hidden)]
pub fn test_db() -> (tempfile_dir::Dir, Db) {
    let d = tempfile_dir::Dir::new();
    let db = Db::open(&d.0.join("test.db"), Arc::new(Secrets::session())).unwrap();
    (d, db)
}
#[doc(hidden)]
pub mod tempfile_dir {
    pub struct Dir(pub std::path::PathBuf);
    impl Dir {
        #[allow(clippy::new_without_default)]
        pub fn new() -> Self {
            let mut b = [0u8; 8];
            getrandom::fill(&mut b).unwrap();
            let p = std::env::temp_dir().join(format!("imd-core-{:x}", u64::from_le_bytes(b)));
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Dir { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }
}

#[cfg(test)]
mod tests {
    use super::{rows::*, *};

    fn playlist() -> ProviderRow { ProviderRow { name: "One".into(), url: "http://host.example/x".into(), username: Some("someuser".into()), password: Some("S3cretPw".into()), epg_override_urls: "http://guide.example/g?p=Gu1dePw\nhttp://two.example".into(), enabled: true, ..Default::default() } }

    #[test] fn a_login_is_read_back_but_not_readable_in_the_file() {
        let (d, db) = test_db();
        let id = db.save_provider(&playlist()).unwrap();
        assert_eq!(db.provider(id).unwrap().unwrap(), ProviderRow { id, ..playlist() });
        db.save_epg_source(&EpgSourceRow { provider_id: id, url: "http://more.example/g?p=M0rePw".into(), ..Default::default() }).unwrap();
        assert_eq!(db.epg_sources(id).unwrap()[0].url, "http://more.example/g?p=M0rePw");
        assert_eq!(db.provider(id).unwrap().unwrap().guide_urls(), ["http://guide.example/g?p=Gu1dePw", "http://two.example"]);
        drop(db);
        for f in std::fs::read_dir(&d.0).unwrap() {
            let bytes = std::fs::read(f.unwrap().path()).unwrap();
            for s in ["host.example", "someuser", "S3cretPw", "Gu1dePw", "M0rePw"] { assert!(!bytes.windows(s.len()).any(|w| w == s.as_bytes()), "{s} is in the file"); }
        }
    }
    #[test] fn a_database_of_the_first_version_gains_the_later_tables() {
        let d = tempfile_dir::Dir::new();
        let path = d.0.join("test.db");
        let c = connect(&path, OpenFlags::default()).unwrap();
        c.execute_batch(include_str!("schema.sql")).unwrap();
        c.pragma_update(None, "user_version", 1).unwrap();
        c.execute("INSERT INTO state VALUES('k', 'kept')", []).unwrap();
        drop(c);
        let db = Db::open(&path, Arc::new(Secrets::session())).unwrap();
        assert_eq!((db.state("k").unwrap().as_deref(), db.read(|c| c.query_row("SELECT count(*) FROM tmdb_title", [], |r| r.get::<_, i64>(0))).unwrap()), (Some("kept"), 0));
    }
    #[test] fn reading_works_while_a_write_is_open() {
        let (_d, db) = test_db();
        let id = db.save_provider(&playlist()).unwrap();
        db.tx(|c| { c.execute("UPDATE provider SET name = 'Two'", [])?; assert_eq!(db.provider(id).unwrap().unwrap().name, "One"); Ok(()) }).unwrap();
        assert_eq!(db.provider(id).unwrap().unwrap().name, "Two");
    }
    #[test] fn a_failed_write_changes_nothing() {
        let (_d, db) = test_db();
        let id = db.save_provider(&playlist()).unwrap();
        assert!(db.tx(|c| { c.execute("UPDATE provider SET name = 'Two'", [])?; c.execute("nonsense", []) }).is_err());
        assert_eq!(db.provider(id).unwrap().unwrap().name, "One");
    }
    #[test] fn changing_a_row_keeps_what_refers_to_it_and_removing_it_does_not() {
        let (_d, db) = test_db();
        let id = db.save_provider(&playlist()).unwrap();
        db.tx(|c| CategoryRow { provider_id: id, kind: Kind::Live, remote_id: "1".into(), name: "News".into(), ..Default::default() }.insert(c)).unwrap();
        db.save_provider(&ProviderRow { id, name: "Two".into(), ..playlist() }).unwrap();
        let cats = || db.read(|c| all(c, "SELECT * FROM category", [], CategoryRow::from_row)).unwrap();
        assert_eq!(cats()[0].name, "News");
        db.tx(|c| c.execute("DELETE FROM provider WHERE id = ?", [id])).unwrap();
        assert!(cats().is_empty());
    }
    #[test] fn opens_again_and_refuses_a_newer_one() {
        let (d, db) = test_db();
        db.save_provider(&playlist()).unwrap();
        let (p, s) = (d.0.join("test.db"), db.secrets.clone());
        drop(db);
        let db = Db::open(&p, s.clone()).unwrap();
        assert_eq!(db.providers().unwrap().len(), 1);
        db.tx(|c| c.pragma_update(None, "user_version", 99)).unwrap();
        drop(db);
        assert!(Db::open(&p, s).is_err());
    }
    #[test] fn saving_without_the_key_keeps_the_login() {
        let (d, db) = test_db();
        let at = d.0.join("keys.db");
        drop(db);
        let open = |k: u8| Db::open(&at, Arc::new(Secrets::with_key(&[k; 32]))).unwrap();
        let db = open(1);
        let id = db.save_provider(&playlist()).unwrap();
        let g = db.save_epg_source(&EpgSourceRow { provider_id: id, url: "http://more.example/g".into(), ..Default::default() }).unwrap();
        drop(db);
        // The key store wasn't there this time.
        let db = open(2);
        let p = db.provider(id).unwrap().unwrap();
        assert!(p.url.is_empty() && p.password.is_none());
        db.save_provider(&ProviderRow { enabled: false, username: Some("new".into()), ..p }).unwrap();
        let e = db.epg_sources(id).unwrap().remove(0);
        db.save_epg_source(&EpgSourceRow { offset_minutes: 60, ..e }).unwrap();
        drop(db);
        let db = open(1);
        let p = db.provider(id).unwrap().unwrap();
        assert_eq!((p.enabled, p.url.as_str(), p.password.as_deref(), p.username.clone()), (false, "http://host.example/x", Some("S3cretPw"), None));
        let e = db.epg_sources(id).unwrap().remove(0);
        assert_eq!((e.id, e.offset_minutes, e.url.as_str()), (g, 60, "http://more.example/g"));
        // Emptied on purpose, with the key there.
        db.save_provider(&ProviderRow { password: None, ..p }).unwrap();
        assert_eq!(db.provider(id).unwrap().unwrap().password, None);
    }
}
