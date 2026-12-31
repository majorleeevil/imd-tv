//! A network share's video files as films and series; its folders are the categories.
use super::*;
use crate::{Error, smb::{Connected, Share}};
use regex::Regex;
use std::{collections::HashMap, sync::{Mutex, LazyLock}};

const VIDEO: [&str; 11] = ["mkv", "mp4", "m4v", "avi", "ts", "m2ts", "mov", "webm", "mpg", "mpeg", "wmv"];
macro_rules! re { ($name:ident, $re:literal) => { static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).expect("a pattern")); }; }
re!(EPISODE, r"[Ss](\d{1,2})[ ._-]?[Ee](\d{1,3})");
re!(EPISODE_X, r"(?:^|\D)((\d{1,2})x(\d{2,3}))(?:\D|$)");
re!(SEASON_FOLDER, r"(?i)^(season|series|staffel|saison|temporada|stagione|s)\s*\d+$");
// "Show.S02.German.1080p": a season's release folder. Two digits, so a show called "Area S4" keeps its name.
re!(SEASON_RELEASE, r"[ ._-]([Ss]\d{2})(?:[^\dEe]|$)");
re!(YEAR, r"(?:19|20)\d{2}");
re!(JUNK, r"(?i)\b(2160p|1080p|720p|480p|4k|uhd|bluray|blu-ray|brrip|bdrip|web-?dl|webrip|hdtv|dvdrip|x264|x265|h\.?264|h\.?265|hevc|remux)\b");

/// (where the number starts, where it ends, season, episode)
fn number_in(s: &str) -> Option<(usize, usize, i64, i64)> {
    let n = |c: &regex::Captures, i: usize| c[i].parse().unwrap_or(0);
    EPISODE.captures(s).map(|c| (c.get(0).unwrap().start(), c.get(0).unwrap().end(), n(&c, 1), n(&c, 2))).or_else(|| EPISODE_X.captures(s).map(|c| (c.get(1).unwrap().start(), c.get(1).unwrap().end(), n(&c, 2), n(&c, 3))))
}
/// Where the season or episode number starts in a release folder's name; none = it isn't one.
fn release_number(folder: &str) -> Option<usize> { number_in(folder).map(|n| n.0).or_else(|| Some(SEASON_RELEASE.find(folder)?.start())) }
fn clean(s: &str) -> String { s.replace(['.', '_'], " ").split_whitespace().collect::<Vec<_>>().join(" ").trim_matches([' ', '-', '(', '[', ')', ']']).to_string() }
/// "Another.Film.2019.1080p" → ("Another Film", 2019)
pub fn movie_title(base: &str) -> (String, Option<i64>) {
    let digit = |i: Option<usize>| i.and_then(|i| base.as_bytes().get(i)).is_some_and(u8::is_ascii_digit);
    let y = YEAR.find_iter(base).filter(|m| m.start() > 0 && !digit(m.start().checked_sub(1)) && !digit(Some(m.end()))).last();
    let cut = [y.map(|m| m.start()), JUNK.find(base).map(|m| m.start()).filter(|i| *i > 0)].into_iter().flatten().min().unwrap_or(base.len());
    let t = clean(&base[..cut]);
    (if t.is_empty() { clean(base) } else { t }, y.and_then(|m| m.as_str().parse().ok()))
}

#[derive(Clone, Debug, PartialEq)]
pub struct File { pub path: String, pub added: Option<i64> }
#[derive(Clone, Debug, PartialEq)]
pub struct Film { pub path: String, pub category: String, pub title: String, pub year: Option<i64>, pub added: Option<i64> }
/// `episodes`: (path, season, number, title)
#[derive(Clone, Debug, PartialEq)]
pub struct Show { pub id: String, pub category: String, pub name: String, pub episodes: Vec<(String, i64, i64, String)>, pub added: Option<i64> }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Library { pub films: Vec<Film>, pub shows: Vec<Show> }

/// The first folder is the category ("" for files at the top). A file named S01E02 or 1x02 is an episode of the nearest folder that isn't
/// a season's or an episode's own (else of the name before the number, the folder's first: a release's file is often "lol-s01e01.mkv");
/// any other video is a film.
pub fn sort_out(files: &[File]) -> Library {
    let mut l = Library::default();
    let mut at: HashMap<(String, String), usize> = HashMap::new();
    for f in files {
        let seg: Vec<&str> = f.path.split('/').collect();
        let (name, folders) = seg.split_last().expect("one at least");
        let Some((base, kind)) = name.rsplit_once('.') else { continue };
        if name.starts_with('.') || !VIDEO.contains(&kind.to_lowercase().as_str()) { continue; }
        let cat = folders.first().filter(|c| release_number(c).is_none()).copied().unwrap_or("");
        let Some((from, to, season, number)) = number_in(base) else { let (title, year) = movie_title(base); l.films.push(Film { path: f.path.clone(), category: cat.into(), title, year, added: f.added }); continue };
        let folders = &folders[!cat.is_empty() as usize..];
        let some = |s: String| Some(s).filter(|s| !s.is_empty());
        let show = folders.iter().rev().find(|n| !SEASON_FOLDER.is_match(n) && release_number(n).is_none()).map(|n| n.to_string())
            .or_else(|| folders.iter().rev().find_map(|n| some(clean(&n[..release_number(n)?])))).or_else(|| some(clean(&base[..from]))).unwrap_or_else(|| if cat.is_empty() { base } else { cat }.into());
        let title = some(clean(&base[to..])).unwrap_or_else(|| number.to_string());
        let i = *at.entry((cat.into(), show.clone())).or_insert_with(|| { l.shows.push(Show { id: format!("{cat}/{show}"), category: cat.into(), name: show, episodes: vec![], added: None }); l.shows.len() - 1 });
        l.shows[i].episodes.push((f.path.clone(), season, number, title));
        l.shows[i].added = l.shows[i].added.max(f.added);
    }
    for s in &mut l.shows { s.episodes.sort_by_key(|e| (e.1, e.2)); }
    l
}
impl Library {
    /// A folder with films is a film category, one with shows a series category, or both.
    pub fn categories(&self, top: &str) -> Vec<Category> {
        let mut l: Vec<Category> = vec![];
        for (c, kind) in self.films.iter().map(|f| (&f.category, Kind::Movie)).chain(self.shows.iter().map(|s| (&s.category, Kind::Series))) {
            if !l.iter().any(|x| x.remote_id == *c && x.kind == kind) { l.push(Category { remote_id: c.clone(), name: if c.is_empty() { top.into() } else { c.clone() }, kind }); }
        }
        l
    }
}

/// Every file under the share's folder, up to a depth and a count, so a whole disk doesn't run away.
pub fn walk(s: &Share) -> Result<Vec<File>> {
    fn folder(s: &Share, c: &Connected, rel: &str, depth: usize, out: &mut Vec<File>) -> Result<()> {
        for e in c.list(&s.inside(rel))? {
            // Hidden files, a Synology's @eaDir, #recycle.
            if e.name.starts_with(['.', '@', '#']) { continue; }
            let path = if rel.is_empty() { e.name } else { format!("{rel}/{}", e.name) };
            // One folder that can't be opened doesn't hide the others.
            if e.folder { if depth < 6 && let Err(x) = folder(s, c, &path, depth + 1, out) { if x.passing() { return Err(x); } } }
            else if out.len() < 50_000 { out.push(File { path, added: Some(e.written) }); }
        }
        Ok(())
    }
    let mut l = vec![];
    folder(s, &s.connect()?, "", 0, &mut l)?;
    Ok(l)
}

/// Links are smb:// addresses; the app reads them with the playlist's login.
pub struct ShareSource { share: Share, name: String, skip: Vec<String>, held: Mutex<Option<Library>> }
impl ShareSource {
    pub fn new(share: Share, name: String, skip: Vec<String>) -> Self { Self { share, name, skip, held: Default::default() } }
    fn with<T>(&self, f: impl FnOnce(&Library) -> T) -> Result<T> {
        let mut h = self.held.lock().unwrap_or_else(|e| e.into_inner());
        if h.is_none() { let mut l = sort_out(&walk(&self.share)?); l.films.retain(|f| !self.skip.contains(&f.category)); l.shows.retain(|s| !self.skip.contains(&s.category)); *h = Some(l); }
        Ok(f(h.as_ref().expect("just read")))
    }
    fn url(&self, path: &str) -> String { format!("smb://{}/{}/{}", self.share.server, self.share.share, self.share.inside(path)) }
    fn film(&self, f: &Film) -> Movie { Movie { remote_id: f.path.clone(), category_remote_id: Some(f.category.clone()), name: f.title.clone(), poster: None, year: f.year, rating: None, stream_url: Some(self.url(&f.path)), added: f.added } }
    fn show(s: &Show) -> Series { Series { remote_id: s.id.clone(), category_remote_id: Some(s.category.clone()), name: s.name.clone(), poster: None, year: None, rating: None, added: s.added } }
    fn categories(&self, k: Kind) -> Result<Vec<Category>> { self.with(|l| l.categories(&self.name).into_iter().filter(|c| c.kind == k).collect()) }
}
fn gone() -> Error { Error::data("That is no longer on the share") }
impl PlaylistSource for ShareSource {
    fn live_categories(&self) -> Result<Vec<Category>> { Ok(vec![]) }
    fn live_channels(&self) -> Result<Vec<Channel>> { Ok(vec![]) }
    fn epg_urls(&self) -> Vec<String> { vec![] }
    fn vod_categories(&self) -> Result<Vec<Category>> { self.categories(Kind::Movie) }
    fn series_categories(&self) -> Result<Vec<Category>> { self.categories(Kind::Series) }
    fn movies(&self, _: &mut dyn FnMut(&[Movie])) -> Result<Vec<Movie>> { self.with(|l| l.films.iter().map(|f| self.film(f)).collect()) }
    fn series(&self, _: &mut dyn FnMut(&[Series])) -> Result<Vec<Series>> { self.with(|l| l.shows.iter().map(Self::show).collect()) }
    fn movie_detail(&self, id: &str) -> Result<MovieDetail> { self.with(|l| l.films.iter().find(|f| f.path == id).map(|f| MovieDetail { movie: self.film(f), ..Default::default() }))?.ok_or_else(gone) }
    fn series_detail(&self, id: &str) -> Result<SeriesDetail> {
        self.with(|l| l.shows.iter().find(|s| s.id == id).map(|s| SeriesDetail { series: Self::show(s), episodes: s.episodes.iter().map(|(p, season, number, title)| Episode { remote_id: p.clone(), season: *season, number: *number, title: title.clone(), stream_url: self.url(p), ..Default::default() }).collect(), ..Default::default() }))?.ok_or_else(gone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sorted(l: &[(&str, i64)]) -> Library { sort_out(&l.iter().map(|(p, t)| File { path: p.to_string(), added: Some(*t) }).collect::<Vec<_>>()) }
    fn shows(l: &[&str]) -> Vec<(String, Vec<(i64, i64)>)> { sorted(&l.iter().map(|p| (*p, 1)).collect::<Vec<_>>()).shows.into_iter().map(|s| (s.id, s.episodes.iter().map(|e| (e.1, e.2)).collect())).collect() }

    #[test] fn titles_and_years() {
        let t = |s: &str| { let (a, b) = movie_title(s); format!("{a}|{}", b.unwrap_or(0)) };
        assert_eq!(["Test Pattern (2024)", "Another.Film.2019.1080p", "Blade Runner 2049 (2017)", "2012", "Home_Video.720p.x264"].map(t), ["Test Pattern|2024", "Another Film|2019", "Blade Runner 2049|2017", "2012|0", "Home Video|0"]);
    }
    #[test] fn folders_become_categories_and_episodes_shows() {
        let l = sorted(&[("Movies/Test Pattern (2024).mkv", 5), ("Movies/Another.Film.2019.1080p.mkv", 6), ("Movies/poster.jpg", 1), ("Movies/.hidden.mkv", 1), ("TV Shows/Test Show/Season 1/Test Show S01E02 The Second One.mp4", 8),
            ("TV Shows/Test Show/Season 1/Test Show S01E01.mp4", 7), ("TV Shows/Other.Show.1x03.mkv", 9), ("loose.mp4", 3)]);
        assert_eq!(l.films.iter().map(|f| format!("{}/{}", f.category, f.title)).collect::<Vec<_>>(), ["Movies/Test Pattern", "Movies/Another Film", "/loose"]);
        assert_eq!(l.shows.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["TV Shows/Test Show", "TV Shows/Other Show"]);
        assert_eq!(l.shows[0].episodes.iter().map(|e| (e.1, e.2, e.3.as_str())).collect::<Vec<_>>(), [(1, 1, "1"), (1, 2, "The Second One")]);
        assert_eq!(l.shows[0].added, Some(8));
        assert_eq!(l.categories("claude").iter().map(|c| format!("{}|{}|{}", c.remote_id, c.name, c.kind.name())).collect::<Vec<_>>(), ["Movies|Movies|MOVIE", "|claude|MOVIE", "TV Shows|TV Shows|SERIES"]);
    }
    #[test] fn a_folder_per_episode_is_not_a_show() {
        let one = |l: &[&str], id: &str, e: &[(i64, i64)]| assert_eq!(shows(l), [(id.to_string(), e.to_vec())]);
        one(&["Test Show/Season 2/S02E05.mkv"], "Test Show/Test Show", &[(2, 5)]);
        one(&["SERIEN/LOL.Last.One.Laughing.Germany.S01E01.German.1080p.WEB.x264-GRP/lol-s01e01.mkv", "SERIEN/LOL.Last.One.Laughing.Germany.S01E02.German.1080p.WEB.x264-GRP/lol-s01e02.mkv", "SERIEN/LOL.Last.One.Laughing.Germany.S02.German.1080p.WEB.x264-GRP/lol-s02e01.mkv"], "SERIEN/LOL Last One Laughing Germany", &[(1, 1), (1, 2), (2, 1)]);
        one(&["TV/Test Show/Test.Show.S01E01.720p/a.s01e01.mkv", "TV/Test Show/Season 1/Test.Show.S01E02.720p/a.s01e02.mkv"], "TV/Test Show", &[(1, 1), (1, 2)]);
        one(&["Test.Show.S01E01.720p/a.s01e01.mkv", "Test.Show.S01E02.720p/a.s01e02.mkv"], "/Test Show", &[(1, 1), (1, 2)]);
        one(&["TV/S01E03/Test.Show.S01E03.mkv"], "TV/Test Show", &[(1, 3)]);
        one(&["TV/Area S4 Stories/S01E01.mkv"], "TV/Area S4 Stories", &[(1, 1)]);
    }
}
