//! Channel logos: which one is shown, the open-source tv-logos matched by name, hand-picked files and the user's logo packs.
use crate::{Error, Result, db::{Db, all, one}, http::{Http, Req}, names::logo_key::{LOGO_FOLDERS, LogoKey, NearKeys, automatic_folders, digits_key, logo_folder_of, logo_key}, now_ms, settings::LogoKind};
use serde_json::Value;
use std::{collections::{HashMap, HashSet}, fs, io::{Read, Write}, path::{Path, PathBuf}, sync::{Arc, Mutex, OnceLock}, time::{Duration, SystemTime}};

pub const TV_LOGOS_RAW: &str = "https://raw.githubusercontent.com/tv-logo/tv-logos/main/";
pub const TREE_URL: &str = "https://api.github.com/repos/tv-logo/tv-logos/git/trees/main";
/// Above this many lists to fetch, the whole tree (about 500 kB) in one request: GitHub allows 60 an hour.
const WHOLE_TREE_FROM: usize = 9;
const WEEK: Duration = Duration::from_secs(7 * 24 * 3600);
/// One letter apart is only looked for in the likeliest folders: across every country it finds strangers.
const NEAR_FOLDERS: usize = 4;
const FALLBACK_FOLDERS: [&str; 3] = ["united-kingdom", "united-states", "international"];
const IMAGES: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

/// Every logo a channel has: the playlist's, a hand-picked one, a pack's file, a tv-logos path, the guide's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChannelLogos { pub logo: Option<String>, pub custom: Option<String>, pub pack: Option<String>, pub builtin: Option<String>, pub epg: Option<String> }

/// A hand-picked logo first, then each source of the user's order that has one: the next is tried when one fails to load.
pub fn shown_all(l: &ChannelLogos, order: &[LogoKind]) -> Vec<String> {
    l.custom.clone().into_iter().chain(order.iter().filter_map(|k| match k {
        LogoKind::Playlist => l.logo.clone(),
        LogoKind::OpenSource => l.builtin.as_ref().map(|p| format!("{TV_LOGOS_RAW}{p}")),
        LogoKind::Pack => l.pack.clone(),
        LogoKind::Epg => l.epg.clone(),
    })).collect()
}
/// None: the number tile.
pub fn shown(l: &ChannelLogos, order: &[LogoKind]) -> Option<String> { shown_all(l, order).into_iter().next() }

/// `countries/….png` file paths of a GitHub git-trees answer (a cut one is still used); `prefix` goes before each path.
pub fn parse_tree(json: &str, prefix: &str) -> Result<Vec<String>> {
    let v: Value = serde_json::from_str(json)?;
    Ok(v["tree"].as_array().into_iter().flatten().filter_map(|e| {
        let path = format!("{prefix}{}", e["path"].as_str()?);
        (e["type"] == "blob" && path.starts_with("countries/") && path.to_ascii_lowercase().ends_with(".png")).then_some(path)
    }).collect())
}

struct Entry { path: String, key: String, quality: Option<&'static str>, words: HashSet<String> }
#[derive(Default)]
struct Folder { entries: Vec<Entry>, by_key: HashMap<String, Vec<usize>>, near: OnceLock<NearKeys<Vec<usize>>> }

/// tv-logos files by country folder (`countries/<folder>/…`) and logo key.
pub struct TvLogoIndex { folders: Vec<(String, Folder)>, size: usize }

/// The suffix after the last dash most of these names have (the first met of equals), and how many have it.
fn common_suffix<'a>(names: impl Iterator<Item = &'a str>) -> Option<(&'a str, usize)> {
    let mut seen: Vec<(&str, usize)> = vec![];
    for n in names {
        let s = n.rsplit_once('-').map_or("", |x| x.1);
        match seen.iter_mut().find(|x| x.0 == s) { Some(x) => x.1 += 1, None => seen.push((s, 1)) }
    }
    seen.into_iter().rev().max_by_key(|x| x.1)
}

impl TvLogoIndex {
    pub fn new(paths: &[String]) -> Self {
        // (folder, sub-folder path, file name without extension, path)
        let valid: Vec<(&str, &str, &str, &str)> = paths.iter().filter_map(|p| {
            let (dir, file) = p.rsplit_once('/')?;
            let folder = dir.strip_prefix("countries/")?.split('/').next()?;
            Some((folder, dir, file.rsplit_once('.').map_or(file, |x| x.0), p.as_str()))
        }).collect();
        let (mut by_folder, mut by_dir): (HashMap<&str, Vec<&str>>, HashMap<&str, Vec<&str>>) = Default::default();
        for &(folder, dir, base, _) in &valid { by_folder.entry(folder).or_default().push(base); by_dir.entry(dir).or_default().push(base); }
        let folder_cc: HashMap<_, _> = by_folder.into_iter().filter_map(|(f, n)| Some((f, common_suffix(n.into_iter())?.0))).collect();
        // nordic/denmark/…-dk, nordic/norway/…-no: a sub-folder with its own code wins over the folder's.
        let dir_cc: HashMap<_, _> = by_dir.into_iter().filter_map(|(d, n)| Some((d, common_suffix(n.into_iter()).filter(|x| x.1 >= 2)?.0))).collect();
        let mut folders: Vec<(String, Folder)> = vec![];
        for (folder, dir, base, path) in valid {
            let mut name = base.to_lowercase();
            if let Some(cc) = dir_cc.get(dir).or_else(|| folder_cc.get(folder)).filter(|c| !c.is_empty()) && let Some(n) = name.strip_suffix(&format!("-{cc}")) { name = n.into(); }
            let ends = |s: &[&str]| s.iter().any(|s| name.ends_with(s));
            let quality = if ends(&["-uhd", "-4k"]) { Some("uhd") } else if ends(&["-hd", "-fhd"]) { Some("hd") } else { None };
            if quality.is_some() && let Some((n, _)) = name.rsplit_once('-') { name = n.into(); }
            // Compared without dashes and with digits: "bbc-two" = "bbc-2", "itv-1" = "itv1".
            let digits = digits_key(&name);
            let words: HashSet<String> = digits.split('-').map(str::to_string).collect();
            let i = folders.iter().position(|f| f.0 == folder).unwrap_or_else(|| { folders.push((folder.into(), Folder::default())); folders.len() - 1 });
            let f = &mut folders[i].1;
            let key = digits.replace('-', "");
            f.by_key.entry(key.clone()).or_default().push(f.entries.len());
            f.entries.push(Entry { path: path.into(), key, quality, words });
        }
        Self { folders, size: paths.len() }
    }
    pub fn len(&self) -> usize { self.size }
    pub fn is_empty(&self) -> bool { self.size == 0 }
    pub fn has(&self, folder: &str) -> bool { self.folder(folder).is_some() }
    fn folder(&self, name: &str) -> Option<&Folder> { self.folders.iter().find(|f| f.0 == name).map(|f| &f.1) }

    /// The first folder with the key; within it the hinted quality, else the plain file, else the first by path.
    pub fn find(&self, key: &LogoKey, folders: &[&str]) -> Option<&str> {
        let compact = compact(key);
        let in_folders = || folders.iter().filter_map(|f| self.folder(f));
        if let Some(found) = in_folders().find_map(|f| Some(pick(f, f.by_key.get(&compact)?, key))) { return Some(found); }
        // A one-letter spelling difference ("Scifi"/"Syfi"), only when no folder has the key.
        folders.iter().take(NEAR_FOLDERS).filter_map(|f| self.folder(f)).find_map(|f| Some(pick(f, f.near.get_or_init(|| NearKeys::new(f.by_key.clone())).find(&compact)?, key)))
    }

    /// For "Change logo…": the match, the key in `folders`, the key anywhere, then files anywhere with every word of the key.
    pub fn candidates(&self, key: &LogoKey, folders: &[&str], limit: usize) -> Vec<String> {
        let words: HashSet<String> = digits_key(&key.key).split('-').map(str::to_string).collect();
        let compact = compact(key);
        let sorted = |l: Vec<&Entry>| { let mut l: Vec<String> = l.into_iter().map(|e| e.path.clone()).collect(); l.sort(); l };
        let in_folders: Vec<&Entry> = folders.iter().filter_map(|f| self.folder(f)).flat_map(|f| &f.entries).collect();
        let every: Vec<&Entry> = self.folders.iter().flat_map(|f| &f.1.entries).collect();
        let mut seen = HashSet::new();
        self.find(key, folders).map(str::to_string).into_iter()
            .chain(sorted(in_folders.into_iter().filter(|e| e.key == compact).collect()))
            .chain(sorted(every.iter().copied().filter(|e| e.key == compact).collect()))
            .chain(sorted(every.iter().copied().filter(|e| e.key != compact && words.is_subset(&e.words)).collect()))
            .filter(|p| seen.insert(p.clone())).take(limit).collect()
    }
}
fn compact(k: &LogoKey) -> String { digits_key(&k.key).replace('-', "") }
fn pick<'a>(f: &'a Folder, hits: &[usize], key: &LogoKey) -> &'a str {
    let hits = || hits.iter().map(|&i| &f.entries[i]);
    let e = hits().find(|e| e.quality == key.quality).or_else(|| hits().find(|e| e.quality.is_none())).or_else(|| hits().min_by_key(|e| &e.path));
    e.map_or("", |e| &e.path)
}

/// The category's tv-logos folder (nothing when its country isn't chosen), or the TV's country → UK → US → international when
/// it has no country or no folder; `every`: all chosen folders after those, for playlists that name no country at all.
pub fn country_folders<'a>(country: Option<&str>, index: &'a TvLogoIndex, tv_country: Option<&str>, every: bool) -> Vec<&'a str> {
    let have = |name: &str| index.folders.iter().find(|f| f.0 == name).map(|f| f.0.as_str());
    if let Some(f) = logo_folder_of(country) { return have(f).into_iter().collect(); }
    let mut out: Vec<&str> = vec![];
    let rest = every.then(|| index.folders.iter().map(|f| f.0.as_str())).into_iter().flatten();
    for f in logo_folder_of(tv_country).into_iter().chain(FALLBACK_FOLDERS).filter_map(have).chain(rest) { if !out.contains(&f) { out.push(f); } }
    out
}

/// tv-logos file lists of the chosen countries (each kept a week in `dir/lists`), the matching, and hand-picked files.
pub struct LogoRepo { http: Arc<Http>, dir: PathBuf, tv_country: Option<String>, pub tree_url: String, lock: Mutex<()> }

/// The second part of `countries/<folder>/…`.
fn folder_of_path(path: &str) -> Option<&str> { path.split('/').nth(1) }

impl LogoRepo {
    pub fn new(http: Arc<Http>, dir: PathBuf, tv_country: Option<String>) -> Self { Self { http, dir, tv_country, tree_url: TREE_URL.into(), lock: Mutex::new(()) } }
    fn list(&self, folder: &str) -> PathBuf { self.dir.join("lists").join(format!("{folder}.txt")) }

    /// The folders in use: the ones picked in Settings, or by the TV's and the playlists' countries.
    pub fn folders(&self, db: &Db, chosen: Option<&[String]>) -> Result<Vec<&'static str>> {
        if let Some(chosen) = chosen { return Ok(LOGO_FOLDERS.iter().map(|f| f.0).filter(|f| chosen.iter().any(|c| c == f)).collect()); }
        let countries: Vec<String> = db.read(|c| all(c, "SELECT DISTINCT country FROM category WHERE kind = 'LIVE' AND country IS NOT NULL AND hidden = 0", [], |r| r.get(0)))?;
        Ok(automatic_folders(&countries.iter().map(String::as_str).collect::<Vec<_>>(), self.tv_country.as_deref(), false))
    }

    /// Logos in each list downloaded so far.
    pub fn counts(&self) -> HashMap<String, usize> {
        fs::read_dir(self.dir.join("lists")).into_iter().flatten().flatten().filter_map(|f| {
            let name = f.file_name().to_str()?.strip_suffix(".txt")?.to_string();
            Some((name, fs::read_to_string(f.path()).ok()?.lines().filter(|l| !l.is_empty()).count()))
        }).collect()
    }

    /// The lists of `folders` (so only chosen ones are downloaded), fetched again when a week old; a failed fetch keeps the old one.
    pub fn index(&self, folders: &[&str]) -> TvLogoIndex {
        let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let fresh = |f: &&str| fs::metadata(self.list(f)).and_then(|m| m.modified()).is_ok_and(|t| SystemTime::now().duration_since(t).unwrap_or_default() < WEEK);
        let stale: Vec<&str> = folders.iter().copied().filter(|f| !fresh(f)).collect();
        if stale.len() >= WHOLE_TREE_FROM {
            if let Some(paths) = self.fetch(&format!("{}?recursive=1", self.tree_url), "") {
                let mut by: HashMap<&str, Vec<&str>> = HashMap::new();
                for p in &paths { if let Some(f) = folder_of_path(p) { by.entry(f).or_default().push(p); } }
                for f in &stale { self.save(f, by.get(f).map_or(&[], Vec::as_slice)); }
            }
        } else {
            for f in &stale {
                // No network or rate limited: the next would fail too.
                let Some(paths) = self.fetch(&format!("{}:countries/{f}?recursive=1", self.tree_url), &format!("countries/{f}/")) else { break };
                self.save(f, &paths.iter().map(String::as_str).collect::<Vec<_>>());
            }
        }
        let paths: Vec<String> = folders.iter().filter_map(|f| fs::read_to_string(self.list(f)).ok()).flat_map(|t| t.lines().filter(|l| !l.is_empty()).map(str::to_string).collect::<Vec<_>>()).collect();
        TvLogoIndex::new(&paths)
    }

    fn save(&self, folder: &str, paths: &[&str]) {
        let list = self.list(folder);
        if let Err(e) = fs::create_dir_all(self.dir.join("lists")).map_err(Error::from).and_then(|_| crate::settings::write_whole(&list, paths.join("\n").as_bytes())) { log::warn!("tv-logos list: {e}"); }
    }

    /// The .png paths at `url`; `prefix` is put back in front of a folder's own paths. None: try next time.
    fn fetch(&self, url: &str, prefix: &str) -> Option<Vec<String>> {
        match self.http.get(url, &Req { strict: true, timeout: Some(Duration::from_secs(30)), ..Default::default() }).and_then(|a| a.text(32 << 20)).and_then(|t| parse_tree(&t, prefix)) {
            Ok(l) => Some(l).filter(|l| !l.is_empty()),
            Err(Error::Http(404)) if !prefix.is_empty() => Some(vec![]), // a folder renamed or gone
            Err(e) => { log::warn!("tv-logos list: {e}, try next time"); None }
        }
    }

    /// Matches every channel of the playlist; gives how many have a tv-logos file. A list that isn't available changes nothing.
    pub fn refresh(&self, db: &Db, provider: i64, chosen: Option<&[String]>) -> Result<usize> {
        let want = self.folders(db, chosen)?;
        let index = self.index(&want);
        let countries: HashMap<i64, Option<String>> = db.read(|c| all(c, "SELECT id, country FROM category WHERE providerId = ?", [provider], |r| Ok((r.get(0)?, r.get(1)?))))?.into_iter().collect();
        let channels = db.read(|c| all(c, "SELECT id, name, categoryId, builtinLogo FROM channel WHERE providerId = ?", [provider],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, Option<String>>(3)?))))?;
        let every = countries.values().all(|c| logo_folder_of(c.as_deref()).is_none());
        let mut folders: HashMap<Option<&str>, Vec<&str>> = HashMap::new(); // per country, not per channel
        let (mut matched, mut changes) = (0, vec![]);
        for (id, name, category, old) in &channels {
            let country = category.and_then(|c| countries.get(&c)).and_then(Option::as_deref);
            let hit = logo_key(name, true).and_then(|k| index.find(&k, folders.entry(country).or_insert_with(|| country_folders(country, &index, self.tv_country.as_deref(), every))));
            matched += hit.is_some() as usize;
            // Its list couldn't be downloaded: the logo it had stays.
            let logo = hit.or_else(|| old.as_deref().filter(|p| folder_of_path(p).is_none_or(|f| want.contains(&f) && !index.has(f))));
            if logo != old.as_deref() { changes.push((*id, logo)); }
        }
        db.tx(|c| {
            let mut q = c.prepare_cached("UPDATE channel SET builtinLogo = ? WHERE id = ?")?;
            for (id, logo) in &changes { q.execute(rusqlite::params![logo, id])?; }
            Ok(())
        })?;
        Ok(matched)
    }

    /// Up to 8 tv-logos addresses for "Change logo…"; empty when no list is available.
    pub fn candidates(&self, db: &Db, channel: i64, chosen: Option<&[String]>) -> Result<Vec<String>> {
        let Some((name, custom, country)) = db.read(|c| one(c, "SELECT ch.name, ch.customName, k.country FROM channel ch LEFT JOIN category k ON k.id = ch.categoryId WHERE ch.id = ?", [channel],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?))))? else { return Ok(vec![]) };
        let index = self.index(&self.folders(db, chosen)?);
        // The user's rename first, then the playlist's name.
        let mut keys: Vec<LogoKey> = custom.iter().chain([&name]).filter_map(|n| logo_key(n, true)).collect();
        keys.dedup();
        let folders = country_folders(country.as_deref(), &index, self.tv_country.as_deref(), false);
        let mut seen = HashSet::new();
        Ok(keys.iter().flat_map(|k| index.candidates(k, &folders, 8)).filter(|p| seen.insert(p.clone())).map(|p| format!("{TV_LOGOS_RAW}{p}")).collect())
    }

    fn custom_dir(&self) -> PathBuf { self.dir.join("custom") }

    /// A hand-picked file, copied to `custom/<channel>-<time>.<ext>` (a new name, so an old picture is never shown).
    pub fn set_custom_file(&self, db: &Db, channel: i64, file: &Path) -> Result<()> {
        let ext = file.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).filter(|e| IMAGES.contains(&e.as_str()) || e == "svg" || e == "gif").unwrap_or_else(|| "png".into());
        let failed = |_| Error::data("Couldn't copy that picture");
        fs::create_dir_all(self.custom_dir()).map_err(failed)?;
        let mut at = now_ms();
        let target = loop { let t = self.custom_dir().join(format!("{channel}-{at}.{ext}")); if !t.exists() { break t; } at += 1; };
        fs::copy(file, &target).map_err(failed)?;
        self.set_custom(db, channel, target.to_str(), Some(&target))
    }
    pub fn set_custom_url(&self, db: &Db, channel: i64, url: &str) -> Result<()> { self.set_custom(db, channel, Some(url), None) }
    /// "Use automatic logo".
    pub fn clear_custom(&self, db: &Db, channel: i64) -> Result<()> { self.set_custom(db, channel, None, None) }
    fn set_custom(&self, db: &Db, channel: i64, logo: Option<&str>, keep: Option<&Path>) -> Result<()> {
        db.tx(|c| c.execute("UPDATE channel SET customLogo = ? WHERE id = ?", rusqlite::params![logo, channel]).map(|_| ()))?;
        let mine = format!("{channel}-");
        for f in fs::read_dir(self.custom_dir()).into_iter().flatten().flatten() {
            if f.file_name().to_string_lossy().starts_with(&mine) && Some(f.path().as_path()) != keep { let _ = fs::remove_file(f.path()); }
        }
        Ok(())
    }
    /// Deletes hand-picked files no channel uses any more. A minute's grace: a file is written before its channel points at it.
    pub fn prune_custom(&self, db: &Db) -> Result<()> {
        let used: HashSet<String> = db.read(|c| all(c, "SELECT customLogo FROM channel WHERE customLogo IS NOT NULL", [], |r| r.get(0)))?.into_iter().collect();
        for f in fs::read_dir(self.custom_dir()).into_iter().flatten().flatten() {
            let old = f.metadata().and_then(|m| m.modified()).is_ok_and(|t| SystemTime::now().duration_since(t).unwrap_or_default() > Duration::from_secs(60));
            if old && !f.path().to_str().is_some_and(|p| used.contains(p)) { let _ = fs::remove_file(f.path()); }
        }
        Ok(())
    }
}

/// A channel as a pack is matched to it.
pub struct PackChannel { pub id: i64, pub name: String, pub tvg_id: Option<String> }

/// Channel id → pack file name: a file named after the channel's tvg-id (ignoring case), else one whose logo key is the
/// channel's, preferring the channel's quality hint, then no quality, then the first by name.
pub fn match_pack(files: &[String], channels: &[PackChannel]) -> HashMap<i64, String> {
    let base = |f: &str| f.rsplit_once('.').map_or(f, |x| x.0).to_string();
    let (mut by_base, mut by_key): (HashMap<String, &String>, HashMap<String, Vec<(Option<&str>, &String)>>) = Default::default();
    let mut files: Vec<&String> = files.iter().collect();
    files.sort();
    for f in files {
        by_base.entry(base(f).to_lowercase()).or_insert(f);
        if let Some(k) = logo_key(&base(f), true) { by_key.entry(k.key).or_default().push((k.quality, f)); }
    }
    channels.iter().filter_map(|ch| {
        let by_tvg = ch.tvg_id.as_ref().and_then(|t| by_base.get(&t.to_lowercase()).copied());
        let file = by_tvg.or_else(|| {
            let k = logo_key(&ch.name, true)?;
            let hits = by_key.get(&k.key)?;
            hits.iter().find(|h| h.0 == k.quality).or_else(|| hits.iter().find(|h| h.0.is_none())).or_else(|| hits.first()).map(|h| h.1)
        })?;
        Some((ch.id, file.clone()))
    }).collect()
}

#[derive(Debug, PartialEq)]
pub struct PackResult { pub images: usize, pub matched: usize }

/// The user's logo pack per playlist, unpacked into `dir/<playlist>/<time>/` (a new folder per import).
pub struct LogoPacks { dir: PathBuf, lock: Mutex<()> }

fn unreadable() -> Error { Error::data("This zip could not be read") }
fn no_space() -> Error { Error::data("Not enough space to import this pack") }

fn pack_channels(db: &Db, provider: i64) -> Result<(Vec<PackChannel>, HashMap<i64, Option<String>>)> {
    let l = db.read(|c| all(c, "SELECT id, name, tvgId, packLogo FROM channel WHERE providerId = ?", [provider], |r| Ok((PackChannel { id: r.get(0)?, name: r.get(1)?, tvg_id: r.get(2)? }, r.get::<_, Option<String>>(3)?))))?;
    let old = l.iter().map(|(c, p)| (c.id, p.clone())).collect();
    Ok((l.into_iter().map(|x| x.0).collect(), old))
}
fn files_in(dir: &Path) -> Vec<String> { fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|f| f.file_name().into_string().ok()).collect() }

/// Points each channel at its file in `folder`, writing only what changed.
fn apply(db: &Db, provider: i64, folder: &Path) -> Result<usize> {
    let files = files_in(folder);
    let (channels, old) = pack_channels(db, provider)?;
    let matches = match_pack(&files, &channels);
    db.tx(|c| {
        let mut q = c.prepare_cached("UPDATE channel SET packLogo = ? WHERE id = ?")?;
        for ch in &channels {
            let path = matches.get(&ch.id).map(|f| folder.join(f).to_string_lossy().into_owned());
            if old.get(&ch.id) != Some(&path) { q.execute(rusqlite::params![path, ch.id])?; }
        }
        Ok(())
    })?;
    Ok(matches.values().collect::<HashSet<_>>().len())
}

/// The images of `zip` into `target`, flat: only the file name of each entry is used.
fn unpack(zip: &Path, target: &Path) -> Result<usize> {
    let mut zip = zip::ZipArchive::new(fs::File::open(zip).map_err(|_| unreadable())?).map_err(|_| unreadable())?;
    fs::create_dir_all(target).map_err(|_| no_space())?;
    let mut images = 0;
    for i in 0..zip.len() {
        let mut e = zip.by_index(i).map_err(|_| unreadable())?;
        let name = e.name().map_err(|_| unreadable())?.into_owned();
        let base = name.rsplit(['/', '\\']).next().unwrap_or("");
        if e.is_dir() || name.contains("__MACOSX/") || base.starts_with("._") || !base.rsplit_once('.').is_some_and(|x| IMAGES.contains(&x.1.to_ascii_lowercase().as_str())) { continue; }
        let mut out = fs::File::create(target.join(base)).map_err(|_| no_space())?;
        let mut buf = [0; 64 * 1024];
        loop {
            let n = e.read(&mut buf).map_err(|_| unreadable())?;
            if n == 0 { break; }
            out.write_all(&buf[..n]).map_err(|_| no_space())?;
        }
        images += 1;
    }
    if images == 0 { return Err(Error::data("No images in this zip")); }
    Ok(images)
}

impl LogoPacks {
    pub fn new(dir: PathBuf) -> Self { Self { dir, lock: Mutex::new(()) } }
    fn provider_dir(&self, provider: i64) -> PathBuf { self.dir.join(provider.to_string()) }
    /// One change at a time: a second import would delete the first one's folder under it.
    fn one_at_a_time(&self) -> std::sync::MutexGuard<'_, ()> { self.lock.lock().unwrap_or_else(|e| e.into_inner()) }
    /// The pack folder in use: the newest.
    fn current(&self, provider: i64) -> Option<PathBuf> {
        fs::read_dir(self.provider_dir(provider)).ok()?.flatten().filter(|f| f.path().is_dir()).max_by_key(|f| f.file_name().to_str().and_then(|n| n.parse::<i64>().ok())).map(|f| f.path())
    }

    pub fn import(&self, db: &Db, provider: i64, zip: &Path) -> Result<PackResult> {
        let _one = self.one_at_a_time();
        let mut at = now_ms();
        let target = loop { let t = self.provider_dir(provider).join(at.to_string()); if !t.exists() { break t; } at += 1; };
        // Not applied: the folder must go, or the next rematch would take it as the current pack.
        let done = unpack(zip, &target).and_then(|images| Ok(PackResult { images, matched: apply(db, provider, &target)? }));
        if done.is_err() { let _ = fs::remove_dir_all(&target); return done; }
        for f in fs::read_dir(self.provider_dir(provider)).into_iter().flatten().flatten() { if f.path() != target { let _ = fs::remove_dir_all(f.path()); } }
        done
    }
    /// After a playlist update: new channels get their pack logo without a re-import. No pack: nothing.
    pub fn rematch(&self, db: &Db, provider: i64) -> Result<()> {
        let _one = self.one_at_a_time();
        match self.current(provider) { Some(f) => apply(db, provider, &f).map(|_| ()), None => Ok(()) }
    }
    pub fn remove(&self, db: &Db, provider: i64) -> Result<()> {
        let _one = self.one_at_a_time();
        db.tx(|c| c.execute("UPDATE channel SET packLogo = NULL WHERE providerId = ?", [provider]).map(|_| ()))?;
        let _ = fs::remove_dir_all(self.provider_dir(provider));
        Ok(())
    }
    /// How many different pack files the playlist's channels use.
    pub fn count(db: &Db, provider: i64) -> Result<i64> {
        db.read(|c| c.query_row("SELECT count(DISTINCT packLogo) FROM channel WHERE providerId = ? AND packLogo IS NOT NULL", [provider], |r| r.get(0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::{rows::*, tempfile_dir::Dir, test_db}, http::testing::{Answer, Server}, lists::tests::{provider, row}, model::Kind};
    use LogoKind::{OpenSource as O, Pack as K, Playlist as P};

    // ShownLogoTest
    fn l(logo: Option<&str>, builtin: Option<&str>, pack: Option<&str>, custom: Option<&str>) -> ChannelLogos {
        let s = |v: Option<&str>| v.map(String::from);
        ChannelLogos { logo: s(logo), builtin: s(builtin), pack: s(pack), custom: s(custom), epg: None }
    }
    #[test] fn first_available_in_order() {
        let url = format!("{TV_LOGOS_RAW}b.png");
        let all = l(Some("l"), Some("b.png"), Some("/p.png"), None);
        assert_eq!([shown(&all, &[P, O]), shown(&all, &[O, P]), shown(&all, &[K, O, P])], [Some("l".into()), Some(url.clone()), Some("/p.png".into())]);
        let no_pack = l(Some("l"), Some("b.png"), None, None);
        assert_eq!([shown(&no_pack, &[K, O, P]), shown(&no_pack, &[K, P, O])], [Some(url.clone()), Some("l".into())]);
        let no_logo = l(None, Some("b.png"), None, None);
        assert_eq!([shown(&no_logo, &[P]), shown(&no_logo, &[P, O])], [None, Some(url)]);
        assert_eq!(shown(&l(Some("l"), None, None, None), &[O]), None); // open-source only: no playlist fallback
    }
    #[test] fn custom_always_wins_and_fallbacks_follow() {
        for o in [&[P][..], &[O, P], &[K, O, P]] { assert_eq!(shown(&l(Some("l"), Some("b"), Some("p"), Some("c")), o), Some("c".into())); }
        assert_eq!(shown(&ChannelLogos::default(), &[K, O, P]), None);
        assert_eq!(shown_all(&l(Some("l"), Some("b.png"), None, Some("c")), &[K, O, P]), ["c".into(), format!("{TV_LOGOS_RAW}b.png"), "l".into()]);
    }

    // TvLogosTest, with 1.5's tree.json fixture: two other files and ten logos.
    const FILES: [&str; 12] = ["README.md", "countries/united-kingdom/hd", "countries/united-kingdom/bbc-one-uk.png", "countries/united-kingdom/bbc-one-hd-uk.png",
        "countries/united-kingdom/sky-sports-main-event-uk.png", "countries/united-kingdom/hd/sky-sports-main-event-uhd-uk.png", "countries/united-kingdom/sky-cinema-hd-uk.png",
        "countries/united-states/cnn-us.png", "countries/united-states/sport-us.png", "countries/germany/das-erste-de.png", "countries/international/fashion-tv-int.png", "countries/united-kingdom/sky-news.png"];
    fn tree(files: &[&str]) -> String {
        serde_json::json!({ "tree": files.iter().map(|f| serde_json::json!({ "path": f, "type": if f.ends_with("/hd") { "tree" } else { "blob" } })).collect::<Vec<_>>() }).to_string()
    }
    fn index_of(files: &[&str]) -> TvLogoIndex { TvLogoIndex::new(&files.iter().map(|f| f.to_string()).collect::<Vec<_>>()) }
    fn index() -> TvLogoIndex { TvLogoIndex::new(&parse_tree(&tree(&FILES), "").unwrap()) }
    fn key(k: &str, q: Option<&'static str>) -> LogoKey { LogoKey { key: k.into(), quality: q } }
    const UK: [&str; 1] = ["united-kingdom"];

    #[test] fn parses_only_country_png_blobs() { assert_eq!(parse_tree(&tree(&FILES), "").unwrap().len(), 10) }
    #[test] fn prefers_quality_then_plain() {
        let i = index();
        assert_eq!(i.find(&key("sky-sports-main-event", Some("uhd")), &UK), Some("countries/united-kingdom/hd/sky-sports-main-event-uhd-uk.png"));
        assert_eq!(i.find(&key("sky-sports-main-event", None), &UK), Some("countries/united-kingdom/sky-sports-main-event-uk.png"));
        assert_eq!(i.find(&key("bbc-one", Some("uhd")), &UK), Some("countries/united-kingdom/bbc-one-uk.png")); // no uhd → plain
        assert_eq!(i.find(&key("sky-cinema", None), &UK), Some("countries/united-kingdom/sky-cinema-hd-uk.png")); // no plain → any
        assert_eq!(i.find(&key("sky-news", None), &UK), Some("countries/united-kingdom/sky-news.png"));
        assert_eq!(i.find(&key("cnn", None), &country_folders(Some("GB"), &i, None, false)), None);
    }
    #[test] fn folders_of_a_country() {
        let i = index();
        let f = |c, tv, every| country_folders(c, &i, tv, every);
        assert_eq!((f(Some("GB"), None, false), f(Some("DE"), None, false)), (vec!["united-kingdom"], vec!["germany"]));
        let fallback = FALLBACK_FOLDERS.to_vec();
        for c in [None, Some("script:Arab"), Some("ZZ")] { assert_eq!(f(c, None, false), fallback); }
        assert_eq!(f(None, Some("DE"), false), [&["germany"][..], &fallback].concat());
        assert_eq!(f(None, None, true), [&fallback[..], &["germany"]].concat());
        assert!(f(Some("ES"), None, false).is_empty()); // known, but not chosen
    }
    #[test] fn folder_paths_get_their_prefix() {
        assert_eq!(parse_tree(r#"{"tree":[{"path":"la-1-es.png","type":"blob"},{"path":"x.md","type":"blob"}]}"#, "countries/spain/").unwrap(), ["countries/spain/la-1-es.png"]);
    }
    #[test] fn every_country_has_one_folder() {
        let all: Vec<_> = LOGO_FOLDERS.iter().flat_map(|f| f.1).collect();
        assert_eq!(all.len(), all.iter().collect::<HashSet<_>>().len());
    }
    #[test] fn sub_folder_suffixes_are_dropped() {
        let i = index_of(&["countries/nordic/denmark/tv-2-dk.png", "countries/nordic/denmark/dr1-dk.png", "countries/nordic/norway/nrk1-no.png", "countries/nordic/norway/nrk2-no.png", "countries/nordic/norway/tv-2-no.png"]);
        assert_eq!(i.find(&key("dr1", None), &["nordic"]), Some("countries/nordic/denmark/dr1-dk.png"));
        assert_eq!(country_folders(Some("DK"), &i, None, false), ["nordic"]);
    }
    #[test] fn candidates_key_first_then_all_words() {
        let i = index();
        let (main, uhd) = ("countries/united-kingdom/sky-sports-main-event-uk.png", "countries/united-kingdom/hd/sky-sports-main-event-uhd-uk.png");
        assert_eq!(i.candidates(&key("sky-sports-main-event", None), &UK, 8), [main, uhd]);
        let mut got = i.candidates(&key("sky", None), &["germany"], 8); got.sort();
        assert_eq!(got, [uhd, "countries/united-kingdom/sky-cinema-hd-uk.png", "countries/united-kingdom/sky-news.png", main]);
        assert_eq!(i.candidates(&key("cnn", None), &UK, 8)[0], "countries/united-states/cnn-us.png");
    }
    #[test] fn number_words_spacing_and_plus_one() {
        let i = index_of(&["countries/united-kingdom/bbc-two-hd-uk.png", "countries/united-kingdom/bbc-two-uk.png", "countries/united-kingdom/itv-1-plus-uk.png", "countries/united-kingdom/itv-1-uk.png", "countries/united-kingdom/e4-uk.png"]);
        for (name, file) in [("UK: BBC 2 HD", "bbc-two-hd-uk"), ("UK: ITV1 +1", "itv-1-plus-uk"), ("UK: ITV1 HD", "itv-1-uk"), ("UK: E 4", "e4-uk")] {
            assert_eq!(i.find(&logo_key(name, true).unwrap(), &UK), Some(format!("countries/united-kingdom/{file}.png").as_str()), "{name}");
        }
    }

    // LogoRepositoryTest
    const UK_LIST: [&str; 6] = ["bbc-one-uk.png", "bbc-one-hd-uk.png", "sky-sports-main-event-uk.png", "hd/sky-sports-main-event-uhd-uk.png", "sky-cinema-hd-uk.png", "sky-news.png"];
    fn server(f: impl Fn(&str) -> Answer + Send + Sync + 'static) -> Server { Server::new(move |p, _| f(p)) }
    fn uk_server() -> Server { server(|_| tree(&UK_LIST).into()) }
    fn repo(d: &Dir, s: &Server) -> LogoRepo { LogoRepo { tree_url: format!("{}/tree", s.base), ..LogoRepo::new(Arc::new(Http::new()), d.0.clone(), Some("GB".into())) } }
    fn chosen(f: &[&str]) -> Option<Vec<String>> { Some(f.iter().map(|s| s.to_string()).collect()) }
    fn asked(s: &Server) -> usize { s.seen.lock().unwrap().len() }
    fn age(r: &LogoRepo, folder: &str, days: u64) { fs::File::options().write(true).open(r.list(folder)).unwrap().set_modified(SystemTime::now() - Duration::from_secs(days * 86_400)).unwrap(); }
    fn channel(db: &Db, name: &str, country: Option<&str>, builtin: Option<&str>) -> (i64, i64) {
        let p = db.providers().unwrap().first().map(|p| p.id).unwrap_or_else(|| provider(db, "p"));
        let cat = db.tx(|c| CategoryRow { provider_id: p, kind: Kind::Live, remote_id: format!("c{name}"), name: "x".into(), country: country.map(Into::into), ..Default::default() }.insert(c)).unwrap();
        (p, db.tx(|c| ChannelRow { name: name.into(), builtin_logo: builtin.map(Into::into), ..row(p, cat, name) }.insert(c)).unwrap())
    }
    fn get(db: &Db, id: i64) -> ChannelRow { db.read(|c| c.query_row("SELECT * FROM channel WHERE id = ?", [id], ChannelRow::from_row)).unwrap() }

    #[test] fn refresh_writes_and_clears() {
        let ((d, db), s) = (test_db(), uk_server());
        let (p, id) = channel(&db, "UK: Sky Sports Main Event ᵁᴴᴰ", Some("GB"), None);
        let (r, c) = (repo(&d, &s), chosen(&UK));
        assert_eq!(r.refresh(&db, p, c.as_deref()).unwrap(), 1);
        assert_eq!(get(&db, id).builtin_logo.as_deref(), Some("countries/united-kingdom/hd/sky-sports-main-event-uhd-uk.png"));
        db.tx(|x| x.execute("UPDATE channel SET name = 'Nothing Like It'", [])).unwrap();
        assert_eq!((r.refresh(&db, p, c.as_deref()).unwrap(), get(&db, id).builtin_logo), (0, None));
    }
    #[test] fn cache_used_for_a_week() {
        let (d, s) = (Dir::new(), uk_server());
        let r = repo(&d, &s);
        assert_eq!((r.index(&UK).len(), asked(&s)), (6, 1));
        age(&r, "united-kingdom", 6);
        repo(&d, &s).index(&UK);
        assert_eq!(asked(&s), 1);
        age(&r, "united-kingdom", 7);
        repo(&d, &s).index(&UK);
        assert_eq!(asked(&s), 2);
    }
    #[test] fn stale_cache_used_on_403() {
        let d = Dir::new();
        let first = uk_server();
        repo(&d, &first).index(&UK);
        let limited = server(|_| Answer::status(403));
        let r = repo(&d, &limited);
        age(&r, "united-kingdom", 8);
        assert_eq!((r.index(&UK).len(), asked(&limited)), (6, 1));
    }
    #[test] fn no_cache_and_fetch_fails_leaves_builtin_untouched() {
        let (d, db) = test_db();
        let (p, id) = channel(&db, "BBC One", Some("GB"), Some("x"));
        let r = LogoRepo { tree_url: "http://127.0.0.1:1/tree".into(), ..LogoRepo::new(Arc::new(Http::new()), d.0.clone(), None) };
        assert_eq!((r.refresh(&db, p, chosen(&UK).as_deref()).unwrap(), get(&db, id).builtin_logo.as_deref()), (0, Some("x")));
    }
    #[test] fn custom_file_copied_old_one_deleted_and_automatic_clears() {
        let ((d, db), s) = (test_db(), uk_server());
        let (_, id) = channel(&db, "Dave", Some("GB"), None);
        let r = repo(&d, &s);
        let (one, two) = (d.0.join("one.png"), d.0.join("two.jpg"));
        fs::write(&one, "one").unwrap(); fs::write(&two, "two").unwrap();
        r.set_custom_file(&db, id, &one).unwrap();
        let first = get(&db, id).custom_logo.unwrap();
        r.set_custom_file(&db, id, &two).unwrap();
        let second = get(&db, id).custom_logo.unwrap();
        assert_ne!(first, second);
        assert_eq!((files_in(&r.custom_dir()).len(), fs::read_to_string(&second).unwrap()), (1, "two".into()));
        r.prune_custom(&db).unwrap();
        r.clear_custom(&db, id).unwrap();
        assert!(get(&db, id).custom_logo.is_none() && !Path::new(&second).exists());
        let url = format!("{TV_LOGOS_RAW}countries/united-kingdom/dave-uk.png");
        r.set_custom_url(&db, id, &url).unwrap();
        assert_eq!(get(&db, id).custom_logo, Some(url));
    }
    #[test] fn only_chosen_countries_are_downloaded() {
        let (d, s) = (Dir::new(), server(|p| if p.contains("germany") { tree(&["das-erste-de.png"]).into() } else { tree(&UK_LIST).into() }));
        let r = repo(&d, &s);
        r.index(&UK);
        assert_eq!(*s.seen.lock().unwrap(), ["/tree:countries/united-kingdom?recursive=1"]);
        assert_eq!(r.counts(), HashMap::from([("united-kingdom".to_string(), 6)]));
        r.index(&["united-kingdom", "germany"]);
        assert_eq!(s.seen.lock().unwrap().last().unwrap(), "/tree:countries/germany?recursive=1");
    }
    #[test] fn many_countries_are_one_request() {
        let (d, s) = (Dir::new(), server(|_| tree(&FILES).into()));
        assert_eq!(repo(&d, &s).index(&LOGO_FOLDERS.iter().map(|f| f.0).collect::<Vec<_>>()).len(), 10);
        assert_eq!(*s.seen.lock().unwrap(), ["/tree?recursive=1"]);
    }
    #[test] fn deselected_country_is_no_longer_used() {
        let ((d, db), s) = (test_db(), uk_server());
        let (p, id) = channel(&db, "UK: Sky News", Some("GB"), None);
        assert_eq!(repo(&d, &s).refresh(&db, p, chosen(&UK).as_deref()).unwrap(), 1);
        assert_eq!((repo(&d, &s).refresh(&db, p, chosen(&[]).as_deref()).unwrap(), get(&db, id).builtin_logo), (0, None));
    }
    #[test] fn a_failed_list_keeps_its_channels_logos() {
        let ((d, db), s) = (test_db(), server(|_| Answer::status(403)));
        let (p, id) = channel(&db, "UK: Sky News", Some("GB"), Some("countries/united-kingdom/sky-news.png"));
        assert_eq!(repo(&d, &s).refresh(&db, p, chosen(&UK).as_deref()).unwrap(), 0);
        assert_eq!(get(&db, id).builtin_logo.as_deref(), Some("countries/united-kingdom/sky-news.png"));
    }
    #[test] fn a_new_install_is_automatic() {
        let ((d, db), s) = (test_db(), uk_server());
        channel(&db, "DE: Das Erste", Some("DE"), None);
        assert_eq!(repo(&d, &s).folders(&db, None).unwrap(), ["germany", "united-kingdom", "international"]);
    }
    #[test] fn candidates_give_addresses() {
        let ((d, db), s) = (test_db(), uk_server());
        let (_, id) = channel(&db, "UK: Sky News", Some("GB"), None);
        assert_eq!(repo(&d, &s).candidates(&db, id, chosen(&UK).as_deref()).unwrap()[0], format!("{TV_LOGOS_RAW}countries/united-kingdom/sky-news.png"));
    }

    // LogoPackTest
    fn zip_of(path: &Path, entries: &[(&str, &[u8])]) -> PathBuf {
        let mut z = zip::ZipWriter::new(fs::File::create(path).unwrap());
        for (n, b) in entries {
            if let Some(dir) = n.strip_suffix('/') { z.add_directory(dir, zip::write::SimpleFileOptions::default()).unwrap(); }
            else { z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap(); z.write_all(b).unwrap(); }
        }
        z.finish().unwrap();
        path.into()
    }
    struct Pack { d: Dir, db: Db, p: i64, packs: LogoPacks }
    impl Pack {
        fn new(names: &[&str]) -> Self {
            let (d, db) = test_db();
            let p = provider(&db, "p");
            let t = Self { packs: LogoPacks::new(d.0.join("logos")), d, db, p };
            for n in names { t.add(n); }
            t
        }
        fn add(&self, n: &str) { self.db.tx(|c| row(self.p, 0, n).insert(c)).unwrap(); }
        fn logo(&self, n: &str) -> Option<String> { self.db.read(|c| c.query_row("SELECT packLogo FROM channel WHERE remoteId = ?", [n], |r| r.get(0))).unwrap() }
        fn import(&self, entries: &[(&str, &[u8])]) -> Result<PackResult> { self.packs.import(&self.db, self.p, &zip_of(&self.d.0.join("in.zip"), entries)) }
        fn folders(&self) -> usize { files_in(&self.packs.provider_dir(self.p)).len() }
    }

    #[test] fn matches_by_tvg_id_then_name() {
        let ch = |id, name: &str, tvg: Option<&str>| PackChannel { id, name: name.into(), tvg_id: tvg.map(Into::into) };
        let files = ["BBC1.UK.png", "bbc-one.png", "sport.jpg", "sky-news-hd.png", "sky-news.webp"].map(String::from);
        let m = match_pack(&files, &[ch(1, "UK: BBC One HD", Some("bbc1.uk")), ch(2, "Sport hevc", None), ch(3, "Sport RAW", None), ch(4, "Sky News", None)]);
        assert_eq!([&m[&1], &m[&2], &m[&3], &m[&4]], ["BBC1.UK.png", "sport.jpg", "sport.jpg", "sky-news.webp"]);
    }
    #[test] fn import_counts_and_stores() {
        let t = Pack::new(&["BBC One", "ITV 1", "Dave"]);
        assert_eq!(t.import(&[("bbc-one.png", b"1"), ("itv-1.JPG", b"2"), ("unused.webp", b"3")]).unwrap(), PackResult { images: 3, matched: 2 });
        let bbc = t.logo("BBC One").unwrap();
        assert!(Path::new(&bbc).exists() && Path::new(&bbc).starts_with(t.packs.provider_dir(t.p)));
        assert!(t.logo("ITV 1").unwrap().ends_with("itv-1.JPG") && t.logo("Dave").is_none());
        assert_eq!(LogoPacks::count(&t.db, t.p).unwrap(), 2);
    }
    #[test] fn zip_slip_and_junk_entries_ignored() {
        let t = Pack::new(&["Evil"]);
        let r = t.import(&[("../../evil.png", b"x"), ("__MACOSX/._a.png", b"x"), ("._b.png", b"x"), ("notes.txt", b"x"), ("sub/", b"")]).unwrap();
        assert_eq!(r, PackResult { images: 1, matched: 1 });
        let evil = PathBuf::from(t.logo("Evil").unwrap());
        assert_eq!(evil.parent().unwrap().parent().unwrap(), t.packs.provider_dir(t.p));
        assert_eq!(files_in(evil.parent().unwrap()), ["evil.png"]);
        assert!(!t.d.0.join("evil.png").exists());
    }
    #[test] fn empty_or_corrupt_zip_changes_nothing() {
        let t = Pack::new(&["Dave"]);
        t.import(&[("dave.png", b"x")]).unwrap();
        let before = t.logo("Dave").unwrap();
        assert_eq!(t.import(&[("readme.txt", b"x")]), Err(Error::data("No images in this zip")));
        let big = zip_of(&t.d.0.join("big.zip"), &[("big.png", &(0..20_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect::<Vec<_>>())]);
        fs::write(&big, &fs::read(&big).unwrap()[..100]).unwrap();
        assert_eq!(t.packs.import(&t.db, t.p, &big), Err(Error::data("This zip could not be read")));
        assert_eq!((t.logo("Dave"), t.folders(), Path::new(&before).exists()), (Some(before.clone()), 1, true));
    }
    #[test] fn reimport_replaces_previous_pack() {
        let t = Pack::new(&["Dave"]);
        t.import(&[("dave.png", b"1")]).unwrap();
        let old = PathBuf::from(t.logo("Dave").unwrap());
        t.import(&[("dave.png", b"2")]).unwrap();
        let new = PathBuf::from(t.logo("Dave").unwrap());
        assert_ne!(old, new);
        assert!(!old.parent().unwrap().exists());
        assert_eq!(fs::read(new).unwrap(), b"2");
    }
    #[test] fn concurrent_imports_leave_a_working_pack() {
        let t = Pack::new(&["Dave"]);
        let zips = ["a.zip", "b.zip"].map(|n| zip_of(&t.d.0.join(n), &[("dave.png", n.as_bytes()), ("x.png", b"x")]));
        std::thread::scope(|s| { for z in &zips { s.spawn(|| t.packs.import(&t.db, t.p, z).unwrap()); } });
        assert!(Path::new(&t.logo("Dave").unwrap()).exists());
        assert_eq!(t.folders(), 1);
    }
    #[test] fn pack_rematched_after_sync_and_removed() {
        let t = Pack::new(&["Dave"]);
        t.packs.rematch(&t.db, t.p).unwrap(); // no pack: nothing
        assert!(t.logo("Dave").is_none());
        t.import(&[("dave.png", b"x"), ("quest.png", b"y")]).unwrap();
        t.add("Quest");
        assert!(t.logo("Quest").is_none());
        t.packs.rematch(&t.db, t.p).unwrap();
        assert!(t.logo("Quest").unwrap().ends_with("quest.png"));
        t.packs.remove(&t.db, t.p).unwrap();
        assert!(t.logo("Dave").is_none() && !t.packs.provider_dir(t.p).exists());
        assert_eq!(LogoPacks::count(&t.db, t.p).unwrap(), 0);
        t.packs.rematch(&t.db, t.p).unwrap();
    }
}
