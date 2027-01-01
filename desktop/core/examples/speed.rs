//! Times on a big database: `cargo run --release --example speed -- COPY/imdtv.db`, with app/tools/provider.py running. It changes the database.
use imd_core::{db::Db, epg::{guide, matcher}, http::Http, providers::Providers, secrets::Secrets, settings::Settings, sync::SyncOptions, search, now_ms, merge};
use std::{sync::Arc, time::Instant};
fn main() {
    let f = std::env::args().nth(1).unwrap();
    let db = Arc::new(Db::open(std::path::Path::new(&f), Arc::new(Secrets::with_key(&[7; 32]))).unwrap());
    let s = Settings { merge_channels: true, ..Default::default() };
    let p = Providers::new(db.clone(), Arc::new(Http::new()));
    let id = p.active().unwrap().unwrap();
    let t = Instant::now(); let r = p.sync_now(id, &SyncOptions::default(), &mut |_| ()); println!("update incl. network {:?} {}", t.elapsed(), r.is_ok());
    let t = Instant::now(); matcher::rematch(&db, id, &s).unwrap(); println!("match {:?}", t.elapsed());
    let ids: Vec<i64> = db.read(|c| imd_core::db::all(c, "SELECT id FROM channel LIMIT 30 OFFSET 9000", [], |r| r.get(0))).unwrap();
    let n = now_ms();
    for _ in 0..3 { let t = Instant::now(); let w = guide::window(&db, &ids, n - 3 * 3_600_000, n + 9 * 3_600_000).unwrap(); println!("window of 30 {:?} ({})", t.elapsed(), w.len()); }
    for q in ["garden", "harbour 1", "zzzz"] { let t = Instant::now(); let r = search::search(&db, &[id], q, &s, n).unwrap(); println!("search {q} {:?} ({} programmes)", t.elapsed(), r.programmes.len()); }
    let _ = merge::Picker::default();
}
