pub mod rows;

use crate::{Result, secrets::Secrets};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use rows::ProviderRow;
use std::{path::Path, sync::{Arc, Mutex, MutexGuard}, time::Duration};

const VERSION: i64 = 1;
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
        if version == 0 {
            let t = write.transaction()?;
            t.execute_batch(include_str!("schema.sql"))?;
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
        let s = &self.secrets;
        let row = ProviderRow { url: s.encrypt(&p.url)?, username: s.encrypt_opt(&p.username)?, password: s.encrypt_opt(&p.password)?, ..p.clone() };
        self.tx(|c| { let new = row.insert(c)?; Ok(if row.id == 0 { new } else { row.id }) })
    }
    fn plain(&self, p: ProviderRow) -> ProviderRow {
        let s = &self.secrets;
        ProviderRow { url: s.decrypt(&p.url).unwrap_or_default(), username: p.username.as_deref().and_then(|v| s.decrypt(v)), password: p.password.as_deref().and_then(|v| s.decrypt(v)), ..p }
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
    use crate::model::*;

    fn playlist() -> ProviderRow { ProviderRow { name: "One".into(), url: "http://host.example/x".into(), username: Some("someuser".into()), password: Some("S3cretPw".into()), enabled: true, ..Default::default() } }

    #[test] fn a_login_is_read_back_but_not_readable_in_the_file() {
        let (d, db) = test_db();
        let id = db.save_provider(&playlist()).unwrap();
        assert_eq!(db.provider(id).unwrap().unwrap(), ProviderRow { id, ..playlist() });
        drop(db);
        for f in std::fs::read_dir(&d.0).unwrap() {
            let bytes = std::fs::read(f.unwrap().path()).unwrap();
            for s in ["host.example", "someuser", "S3cretPw"] { assert!(!bytes.windows(s.len()).any(|w| w == s.as_bytes()), "{s} is in the file"); }
        }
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
}
