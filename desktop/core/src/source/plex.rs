//! Plex: signing in with a code, and a server's film and series libraries as a playlist without live TV.
//! Saved links carry a stand-in for the server's token.
use super::*;
use crate::{Error, http::{Http, Req}, secrets::PASS_TOKEN};
use std::{sync::{Arc, Condvar, Mutex, atomic::{AtomicUsize, Ordering}}, time::Duration};

/// A server the account can use, with the token for it (a shared one has its own) and its addresses, best first.
#[derive(Clone, PartialEq)]
pub struct Server { pub name: String, pub client_id: String, pub token: String, pub addresses: Vec<String> }

/// plex.tv's sign-in by code: no password goes through the app.
pub struct Auth { pub http: Arc<Http>, pub client: String }
impl Auth {
    fn ask(&self, url: &str, token: Option<&str>, post: bool, timeout: Option<Duration>) -> Result<Json> {
        let mut h = vec![("Accept", "application/json"), ("X-Plex-Client-Identifier", self.client.as_str()), ("X-Plex-Product", "IMD TV")];
        if let Some(t) = token { h.push(("X-Plex-Token", t)); }
        json(self.http.get(url, &Req { headers: &h, strict: url.starts_with("https://plex.tv/"), post: post.then_some(("application/json", b"")), timeout, ..Default::default() })?)
    }
    /// (id, the code to enter at plex.tv/link)
    pub fn code(&self) -> Result<(i64, String)> {
        let v = self.ask("https://plex.tv/api/v2/pins?strong=false", None, true, None)?;
        number(&v, "id").zip(text(&v, "code")).ok_or_else(|| Error::data("Plex gave no code"))
    }
    /// The account's token once the code was entered; none while waiting. Http(404): the code ran out.
    pub fn entered(&self, id: i64) -> Result<Option<String>> { Ok(text(&self.ask(&format!("https://plex.tv/api/v2/pins/{id}"), None, false, None)?, "authToken")) }
    pub fn servers(&self, account: &str) -> Result<Vec<Server>> {
        let v = self.ask("https://plex.tv/api/v2/resources?includeHttps=1&includeRelay=1", Some(account), false, None)?;
        Ok(v.as_array().into_iter().flatten().filter(|r| text(r, "provides").is_some_and(|p| p.split(',').any(|x| x == "server"))).filter_map(|r| Some(Server {
            name: text(r, "name")?, client_id: text(r, "clientIdentifier")?, token: text(r, "accessToken").unwrap_or_else(|| account.into()), addresses: in_order(list(r, "connections")),
        })).collect())
    }
    /// The first address that answers: a shared server's local one is on someone else's network.
    pub fn reachable(&self, s: &Server) -> Option<String> {
        s.addresses.iter().find(|a| self.http.get(&format!("{a}/identity"), &Req { headers: &[("X-Plex-Token", &s.token), ("X-Plex-Client-Identifier", &self.client)], timeout: Some(Duration::from_secs(4)), ..Default::default() }).is_ok()).cloned()
    }
    pub fn libraries(&self, base: &str, token: &str) -> Result<Vec<Category>> { Ok(libraries(&self.ask(&format!("{base}/library/sections"), Some(token), false, None)?)) }
}
fn libraries(v: &Json) -> Vec<Category> {
    list(&v["MediaContainer"], "Directory").iter().filter_map(|d| {
        let kind = match d["type"].as_str()? { "movie" => Kind::Movie, "show" => Kind::Series, _ => return None };
        Some(Category { remote_id: text(d, "key")?, name: text(d, "title").unwrap_or_default(), kind })
    }).collect()
}
/// Direct before relayed, local before remote, https before http.
fn in_order(l: &[Json]) -> Vec<String> {
    let is = |c: &Json, k: &str| c[k].as_bool().unwrap_or(false);
    let mut l: Vec<&Json> = l.iter().collect();
    l.sort_by_key(|c| (is(c, "relay"), !is(c, "local"), c["protocol"] != "https"));
    l.iter().filter_map(|c| Some(text(c, "uri")?.trim_end_matches('/').to_string())).collect()
}

const PAGE: usize = 2000;
/// A busy shared server takes 4 to 30 ms a series: 2000 of them passed the minute a request may take.
const SERIES_PAGE: usize = 500;
/// Requests at once, over all libraries.
const AT_ONCE: usize = 3;

pub struct PlexSource { base: String, token: String, client: String, skip: Vec<String>, http: Arc<Http>, sections: Mutex<Option<Vec<Category>>>, free: Mutex<usize>, freed: Condvar }
impl PlexSource {
    pub fn new(base: &str, token: String, client: String, skip: Vec<String>, http: Arc<Http>) -> Self {
        Self { base: base.trim().trim_end_matches('/').into(), token, client, skip, http, sections: Default::default(), free: Mutex::new(AT_ONCE), freed: Condvar::new() }
    }
    fn send(&self, url: &str) -> Result<crate::http::Response> { self.http.get(url, &Req { headers: &[("Accept", "application/json"), ("X-Plex-Token", &self.token), ("X-Plex-Client-Identifier", &self.client)], ..Default::default() }) }
    fn get(&self, path: &str, q: &[(&str, &str)]) -> Result<Json> { Ok(json(self.send(&address(&self.base, path, q))?)?["MediaContainer"].take()) }
    fn sections(&self, kind: Kind) -> Result<Vec<Category>> {
        let mut held = self.sections.lock().unwrap_or_else(|e| e.into_inner());
        if held.is_none() { *held = Some(libraries(&json(self.send(&format!("{}/library/sections", self.base))?)?)); }
        Ok(held.iter().flatten().filter(|c| c.kind == kind && !self.skip.contains(&c.remote_id)).cloned().collect())
    }
    /// A library's items and how many it holds: the first page gives the count, the rest come a few at a time.
    // shortcut: a replaced file is taken to change updatedAt; if an old part ever shows up, load everything now and then.
    fn all(&self, key: &str, page: usize, since: Option<i64>, fetched: Fetched) -> Result<(Vec<Json>, usize)> {
        let since = since.map(|t| (t / 1000).to_string());
        let at = |start: usize, size: usize, changed: bool| -> Result<Json> {
            let mut free = self.freed.wait_while(self.free.lock().unwrap(), |f| *f == 0).unwrap();
            *free -= 1;
            drop(free);
            let (start, size) = (start.to_string(), size.to_string());
            let mut q: Vec<(&str, &str)> = vec![];
            if let Some(t) = since.as_deref().filter(|_| changed) { q.push(("updatedAt>>", t)); }
            q.extend([("X-Plex-Container-Start", start.as_str()), ("X-Plex-Container-Size", &size), ("excludeFields", "summary"), ("includeGuids", "0"), ("excludeElements", "Genre,Country,Director,Writer,Role,Collection,Label,Image,UltraBlurColors")]);
            let r = self.get(&format!("/library/sections/{key}/all"), &q);
            *self.free.lock().unwrap() += 1;
            self.freed.notify_one();
            r
        };
        let items = |v: &mut Json| match v["Metadata"].take() { Json::Array(l) => l, _ => vec![] };
        let mut first = at(0, page, true)?;
        let matching = number(&first, "totalSize").unwrap_or(0) as usize;
        let total = if since.is_none() { matching } else { number(&at(0, 0, false)?, "totalSize").unwrap_or(0) as usize };
        let mut l = items(&mut first);
        // By what came, not what was asked for: a server may send fewer.
        let (step, done) = (l.len(), AtomicUsize::new(l.len()));
        fetched(step, Some(matching));
        let starts: Vec<usize> = if step == 0 { vec![] } else { (step..matching).step_by(step).collect() };
        for p in side_by_side(AT_ONCE, &starts, |s| at(*s, page, true).map(|mut v| { let l = items(&mut v); fetched(done.fetch_add(l.len(), Ordering::Relaxed) + l.len(), Some(matching)); l })) { l.extend(p?); }
        Ok((l, total))
    }
    fn image(&self, path: Option<String>, w: &str, h: &str) -> Option<String> { Some(address(&self.base, "/photo/:/transcode", &[("width", w), ("height", h), ("minSize", "1"), ("upscale", "1"), ("url", &path?), ("X-Plex-Token", PASS_TOKEN)])) }
    fn stream(&self, i: &Json) -> Option<String> { Some(address(&self.base, i["Media"][0]["Part"][0]["key"].as_str()?, &[("X-Plex-Token", PASS_TOKEN)])) }
    fn rating(i: &Json) -> Option<f64> { i["audienceRating"].as_f64().or(i["rating"].as_f64()) }
    fn movie(&self, i: &Json, cat: Option<&str>) -> Option<Movie> {
        Some(Movie { remote_id: text(i, "ratingKey")?, category_remote_id: cat.map(Into::into), name: text(i, "title").unwrap_or_default(), poster: self.image(text(i, "thumb"), "300", "450"), year: number(i, "year"), rating: Self::rating(i), stream_url: self.stream(i), added: number(i, "addedAt").map(|t| t * 1000) })
    }
    fn one_series(&self, i: &Json, cat: Option<&str>) -> Option<Series> {
        Some(Series { remote_id: text(i, "ratingKey")?, category_remote_id: cat.map(Into::into), name: text(i, "title").unwrap_or_default(), poster: self.image(text(i, "thumb"), "300", "450"), year: number(i, "year"), rating: Self::rating(i), added: number(i, "addedAt").map(|t| t * 1000) })
    }
    fn item(&self, id: &str, q: &[(&str, &str)]) -> Result<Json> { Some(self.get(&format!("/library/metadata/{id}"), q)?["Metadata"][0].take()).filter(|v| !v.is_null()).ok_or_else(|| Error::data("That is no longer on the server")) }
}
fn tags(i: &Json, k: &str, most: usize) -> Option<String> { joined(list(i, k).iter().take(most).filter_map(|t| text(t, "tag"))) }

impl PlaylistSource for PlexSource {
    fn live_categories(&self) -> Result<Vec<Category>> { Ok(vec![]) }
    fn live_channels(&self) -> Result<Vec<Channel>> { Ok(vec![]) }
    fn epg_urls(&self) -> Vec<String> { vec![] }
    fn vod_categories(&self) -> Result<Vec<Category>> { self.sections(Kind::Movie) }
    fn series_categories(&self) -> Result<Vec<Category>> { self.sections(Kind::Series) }
    fn movies(&self, _: &mut dyn FnMut(&[Movie])) -> Result<Vec<Movie>> { whole(self.sections(Kind::Movie)?, |c| self.movies_in(c, None, &|_, _| ())) }
    fn series(&self, _: &mut dyn FnMut(&[Series])) -> Result<Vec<Series>> { whole(self.sections(Kind::Series)?, |c| self.series_in(c, None, &|_, _| ())) }
    fn movies_in(&self, cat: &str, since: Option<i64>, fetched: Fetched) -> Result<Option<Page<Movie>>> { let (l, total) = self.all(cat, PAGE, since, fetched)?; Ok(Some(Page { items: l.iter().filter_map(|i| self.movie(i, Some(cat))).collect(), total, changes_only: since.is_some() })) }
    fn series_in(&self, cat: &str, since: Option<i64>, fetched: Fetched) -> Result<Option<Page<Series>>> { let (l, total) = self.all(cat, SERIES_PAGE, since, fetched)?; Ok(Some(Page { items: l.iter().filter_map(|i| self.one_series(i, Some(cat))).collect(), total, changes_only: since.is_some() })) }

    fn movie_detail(&self, id: &str) -> Result<MovieDetail> {
        let m = self.item(id, &[])?;
        Ok(MovieDetail { movie: self.movie(&m, None).unwrap_or_default(), backdrop: self.image(text(&m, "art"), "1280", "720"), plot: text(&m, "summary"), genre: tags(&m, "Genre", 99), director: tags(&m, "Director", 99), cast: tags(&m, "Role", 6),
            duration_secs: number(&m, "duration").map(|d| d / 1000), height: number(&m["Media"][0], "height") })
    }
    fn series_detail(&self, id: &str) -> Result<SeriesDetail> {
        let s = self.item(id, &[])?;
        let l = self.get(&format!("/library/metadata/{id}/allLeaves"), &[])?;
        let episodes = list(&l, "Metadata").iter().filter_map(|e| Some(Episode { remote_id: text(e, "ratingKey")?, season: number(e, "parentIndex").unwrap_or(0), number: number(e, "index").unwrap_or(0), title: text(e, "title").unwrap_or_default(), plot: text(e, "summary"),
            thumb: self.image(text(e, "thumb"), "400", "225"), duration_secs: number(e, "duration").map(|d| d / 1000), stream_url: self.stream(e)? })).collect();
        Ok(SeriesDetail { series: self.one_series(&s, None).unwrap_or_default(), backdrop: self.image(text(&s, "art"), "1280", "720"), plot: text(&s, "summary"), genre: tags(&s, "Genre", 99), episodes })
    }
    /// On Deck, without the next episodes that weren't started.
    fn resume_points(&self) -> Result<Vec<ResumePoint>> {
        Ok(list(&self.get("/library/onDeck", &[])?, "Metadata").iter().filter_map(|m| {
            let (id, position_ms, duration_ms, at) = (text(m, "ratingKey")?, number(m, "viewOffset")?, number(m, "duration").unwrap_or(0), number(m, "lastViewedAt").unwrap_or(0) * 1000);
            match m["type"].as_str()? {
                "movie" => Some(ResumePoint { kind: Kind::Movie, remote_id: id, episode: String::new(), position_ms, duration_ms, at }),
                "episode" => Some(ResumePoint { kind: Kind::Series, remote_id: text(m, "grandparentRatingKey")?, episode: id, position_ms, duration_ms, at }),
                _ => None,
            }
        }).collect())
    }
    /// What Plex's own apps ask: scrobble and unscrobble mark (un)watched, progress keeps a position ("stopped" = not playing now).
    fn report(&self, r: &Report) -> Result<()> {
        let key = if r.episode.is_empty() { &r.remote_id } else { &r.episode };
        let (at, lib) = (r.position_ms.to_string(), ("identifier", "com.plexapp.plugins.library"));
        self.send(&if r.watched { address(&self.base, "/:/scrobble", &[("key", key), lib]) }
            else if r.position_ms > 0 { address(&self.base, "/:/progress", &[("key", key), lib, ("time", &at), ("state", "stopped")]) }
            else { address(&self.base, "/:/unscrobble", &[("key", key), lib]) }).map(|_| ())
    }
    /// Plex's own marker, else the file's chapter named as one: a shared server often has no markers.
    fn intro(&self, id: &str) -> Result<Option<(i64, i64)>> {
        let i = self.item(id, &[("includeMarkers", "1"), ("includeChapters", "1")])?;
        let span = |m: &Json| number(m, "startTimeOffset").unwrap_or(0)..number(m, "endTimeOffset").unwrap_or(0);
        if let Some(m) = list(&i, "Marker").iter().find(|m| m["type"] == "intro" && !span(m).is_empty()) { return Ok(Some((span(m).start, span(m).end))); }
        // Longer than three minutes it isn't a title sequence. A file with both can call its cold open "Intro", so "Opening Credits" wins.
        let l: Vec<(String, std::ops::Range<i64>)> = list(&i, "Chapter").iter().map(|c| (text(c, "tag").unwrap_or_default().trim().to_lowercase(), span(c))).filter(|c| (5_000..=180_000).contains(&(c.1.end - c.1.start))).collect();
        let named = |re: &str| { let re = regex::Regex::new(re).expect("a pattern"); l.iter().find(|c| re.is_match(&c.0)).map(|c| (c.1.start, c.1.end)) };
        Ok(named(r"^((opening|main) (credits|titles?)|title sequence)$").or_else(|| named(r"^(intro(duction)?|opening|op( ?\d+)?)$")))
    }
    /// A file beside the video is a subtitle stream with an address of its own; one inside it has none.
    fn subtitles(&self, id: &str) -> Result<Vec<SideSubtitle>> {
        let i = self.item(id, &[])?;
        Ok(list(&i["Media"][0]["Part"][0], "Stream").iter().filter(|s| number(s, "streamType") == Some(3) && matches!(s["codec"].as_str().map(str::to_lowercase).as_deref(), Some("srt" | "ass" | "ssa" | "vtt" | "webvtt"))).filter_map(|s| Some(SideSubtitle {
            // Asked for as UTF-8, whatever the file is in.
            url: address(&self.base, s["key"].as_str()?, &[("encoding", "utf-8"), ("X-Plex-Token", PASS_TOKEN)]), language: text(s, "languageCode"), label: text(s, "displayTitle"),
        })).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{http::testing::*, secrets::{Login, with_login}};

    // As a real server answers, shortened.
    const SECTIONS: &str = r#"{"MediaContainer":{"Directory":[{"key":"1","type":"movie","title":"Movies"},{"key":"28","type":"movie","title":"Adult"},{"key":"3","type":"show","title":"TV Shows"},{"key":"40","type":"artist","title":"Music"}]}}"#;
    fn query<'a>(p: &'a str, k: &str) -> &'a str { p.split(['?', '&']).find_map(|x| x.strip_prefix(k)?.strip_prefix('=')).unwrap_or("") }
    fn film_page(start: usize) -> String {
        format!(r#"{{"MediaContainer":{{"totalSize":3,"Metadata":[{}]}}}}"#, (start..(start + 2).min(3)).map(|i| format!(r#"{{"ratingKey":"m{i}","title":"Movie {i}","year":2020,"audienceRating":7.5,"addedAt":1648596575,"thumb":"/library/metadata/m{i}/thumb/1","Media":[{{"Part":[{{"key":"/library/parts/{i}/file.mkv"}}]}}]}}"#)).collect::<Vec<_>>().join(","))
    }
    fn chapters(l: &[(&str, i64, i64)]) -> String { format!(r#"{{"MediaContainer":{{"Metadata":[{{"ratingKey":"e","Chapter":[{}]}}]}}}}"#, l.iter().map(|(t, a, b)| format!(r#"{{"tag":"{t}","startTimeOffset":{},"endTimeOffset":{}}}"#, a * 1000, b * 1000)).collect::<Vec<_>>().join(",")) }
    fn server() -> Server_ {
        Server_::new(|p, all| {
            if !all.to_lowercase().contains("x-plex-token: srvtoken") { return Answer::status(401); }
            let show = r#"{"MediaContainer":{"Metadata":[{"ratingKey":"s1","title":"Show","summary":"Plot","art":"/art/1","Genre":[{"tag":"Drama"}]}]}}"#;
            match p.split('?').next().unwrap() {
                "/library/sections" => SECTIONS.into(),
                "/library/sections/1/all" => film_page(query(p, "X-Plex-Container-Start").parse().unwrap()).into(),
                "/library/sections/3/all" => r#"{"MediaContainer":{"totalSize":1,"Metadata":[{"ratingKey":"s1","title":"Show","year":2019,"addedAt":1000}]}}"#.into(),
                "/library/metadata/s1" => show.into(),
                "/library/metadata/s1/allLeaves" => r#"{"MediaContainer":{"Metadata":[{"ratingKey":"e1","title":"Pilot","parentIndex":1,"index":1,"duration":2616740,"Media":[{"Part":[{"key":"/library/parts/91/file.mkv"}]}]},{"ratingKey":"e2","title":"No file","parentIndex":1,"index":2}]}}"#.into(),
                "/library/metadata/e9" => r#"{"MediaContainer":{"Metadata":[{"ratingKey":"e9","Marker":[{"type":"credits","startTimeOffset":9000,"endTimeOffset":9900},{"type":"intro","startTimeOffset":1000,"endTimeOffset":61000}]}]}}"#.into(),
                "/library/metadata/e10" => chapters(&[("Part 01", 0, 339), ("Intro", 339, 397), ("Credits", 3512, 3568)]).into(),
                "/library/metadata/e11" => chapters(&[("Chapter 01", 0, 5), ("Intro", 5, 64), ("Opening Credits", 292, 335)]).into(),
                "/library/metadata/e12" => chapters(&[("Chapter 01", 0, 60), ("Introducing Walt", 60, 120), ("Opening", 120, 900)]).into(),
                "/library/metadata/m7" => r#"{"MediaContainer":{"Metadata":[{"ratingKey":"m7","Media":[{"Part":[{"key":"/library/parts/7/f.mp4","Stream":[{"streamType":1,"codec":"h264"},{"streamType":3,"codec":"srt","languageCode":"fre"},
                    {"streamType":3,"key":"/library/streams/7","codec":"srt","languageCode":"eng","displayTitle":"English (SRT External)"},{"streamType":3,"key":"/library/streams/8","codec":"ass"},{"streamType":3,"key":"/library/streams/9","codec":"pgs"}]}]}]}]}}"#.into(),
                "/library/onDeck" => r#"{"MediaContainer":{"Metadata":[{"type":"episode","ratingKey":"e2","grandparentRatingKey":"s1","viewOffset":456539,"duration":3114195,"lastViewedAt":1795383579},
                    {"type":"episode","ratingKey":"e3","grandparentRatingKey":"s1","duration":437984},{"type":"movie","ratingKey":"m1","viewOffset":1627316,"duration":5800480,"lastViewedAt":1795262856}]}}"#.into(),
                x if x.starts_with("/:/") => "".into(),
                _ => Answer::status(404),
            }
        })
    }
    use crate::http::testing::Server as Server_;
    fn source(s: &Server_) -> PlexSource { PlexSource::new(&format!("{}/", s.base), "srvtoken".into(), "cid".into(), vec!["28".into()], Arc::new(Http::new())) }
    fn movies(s: &Server_) -> Vec<Movie> { source(s).movies(&mut |_| ()).unwrap() }

    #[test] fn libraries_become_categories_without_skipped_ones() {
        let s = server(); let p = source(&s);
        assert_eq!((p.vod_categories().unwrap(), p.series_categories().unwrap().len()), (vec![Category { remote_id: "1".into(), name: "Movies".into(), kind: Kind::Movie }], 1));
        movies(&s);
        assert!(!s.seen.lock().unwrap().iter().any(|p| p.contains("/28/")));
    }
    #[test] fn films_come_in_pages_and_keep_the_token_out_of_links() {
        let s = server();
        let l = movies(&s);
        assert_eq!(l.iter().map(|m| m.remote_id.as_str()).collect::<Vec<_>>(), ["m0", "m1", "m2"]);
        assert_eq!(s.seen.lock().unwrap().iter().filter(|p| p.contains("/1/all")).map(|p| query(p, "X-Plex-Container-Start").to_string()).collect::<Vec<_>>(), ["0", "2"]);
        let (m, login) = (&l[0], Login::new("cid", "srvtoken"));
        assert_eq!((m.category_remote_id.as_deref(), m.added, m.rating), (Some("1"), Some(1648596575000), Some(7.5)));
        let (link, poster) = (m.stream_url.clone().unwrap(), m.poster.clone().unwrap());
        assert!(!link.contains("srvtoken") && !poster.contains("srvtoken"));
        assert!(with_login(&link, Some(&login)).ends_with("/library/parts/0/file.mkv?X-Plex-Token=srvtoken"));
        assert!(with_login(&poster, Some(&login)).contains("X-Plex-Token=srvtoken"));
    }
    #[test] fn series_come_in_small_pages_with_their_playable_episodes() {
        let s = server(); let p = source(&s);
        assert_eq!(p.series(&mut |_| ()).unwrap().len(), 1);
        assert!(s.seen.lock().unwrap().iter().any(|p| p.contains("/3/all") && query(p, "X-Plex-Container-Size") == "500"));
        let d = p.series_detail("s1").unwrap();
        assert_eq!((d.plot.as_deref(), d.genre.as_deref(), d.episodes.len()), (Some("Plot"), Some("Drama"), 1));
        assert_eq!((d.episodes[0].season, d.episodes[0].number, d.episodes[0].duration_secs), (1, 1, Some(2616)));
    }
    #[test] fn only_changes_are_asked_for_with_the_whole_count() {
        let s = server();
        let p = source(&s).movies_in("1", Some(50_000), &|_, _| ()).unwrap().unwrap();
        assert_eq!((p.total, p.changes_only), (3, true));
        assert!(s.seen.lock().unwrap()[0].contains("updatedAt%3E%3E=50&"));
    }
    #[test] fn part_watched_titles_come_and_go() {
        let s = server(); let p = source(&s);
        let at = |kind, id: &str, ep: &str, position_ms, duration_ms, at| ResumePoint { kind, remote_id: id.into(), episode: ep.into(), position_ms, duration_ms, at };
        assert_eq!(p.resume_points().unwrap(), [at(Kind::Series, "s1", "e2", 456539, 3114195, 1795383579000), at(Kind::Movie, "m1", "", 1627316, 5800480, 1795262856000)]);
        let r = |position_ms, watched, ep: &str| Report { kind: Kind::Series, remote_id: "s1".into(), episode: ep.into(), position_ms, duration_ms: 3_000_000, watched, title: "Show".into(), poster: None };
        for x in [r(456_000, false, "e2"), r(0, true, "e2"), r(0, false, "")] { p.report(&x).unwrap(); }
        assert_eq!(s.seen.lock().unwrap()[1..], ["/:/progress?key=e2&identifier=com.plexapp.plugins.library&time=456000&state=stopped", "/:/scrobble?key=e2&identifier=com.plexapp.plugins.library", "/:/unscrobble?key=s1&identifier=com.plexapp.plugins.library"]);
    }
    #[test] fn intros_from_markers_and_chapters() {
        let s = server(); let p = source(&s);
        assert_eq!(["e9", "s1", "e10", "e11", "e12"].map(|e| p.intro(e).unwrap()), [Some((1_000, 61_000)), None, Some((339_000, 397_000)), Some((292_000, 335_000)), None]);
    }
    #[test] fn only_subtitles_beside_the_video() {
        let s = server();
        let l = source(&s).subtitles("m7").unwrap();
        assert_eq!(l.len(), 2);
        assert!(l[0].url.contains("/library/streams/7?encoding=utf-8&X-Plex-Token=%7Eiptvp%7E"), "{}", l[0].url);
        assert_eq!((l[0].language.as_deref(), l[0].label.as_deref()), (Some("eng"), Some("English (SRT External)")));
    }
    #[test] fn signing_in_with_a_code() {
        let asked = AtomicUsize::new(0);
        let s = Server_::new(move |p, _| match p.split('?').next().unwrap() {
            "/web/plex.tv/api/v2/pins" => r#"{"id":7,"code":"ABCD","authToken":null}"#.into(),
            "/web/plex.tv/api/v2/pins/7" => if asked.fetch_add(1, Ordering::Relaxed) == 0 { r#"{"id":7,"code":"ABCD","authToken":null}"#.into() } else { r#"{"id":7,"code":"ABCD","authToken":"acc"}"#.into() },
            "/web/plex.tv/api/v2/resources" => r#"[{"name":"Player","clientIdentifier":"p","provides":"player"},{"name":"Home","clientIdentifier":"h","provides":"server,x","accessToken":"own","connections":[
                {"uri":"https://relay","relay":true,"protocol":"https"},{"uri":"http://remote:80","protocol":"http"},{"uri":"https://remote:443","protocol":"https"},{"uri":"https://lan.plex.direct/","local":true,"protocol":"https"}]}]"#.into(),
            "/web/remote/identity" => "{}".into(),
            _ => Answer::status(404),
        });
        let a = Auth { http: Arc::new(Http::pretending(&s.base)), client: "cid".into() };
        assert_eq!(a.code().unwrap(), (7, "ABCD".into()));
        assert_eq!((a.entered(7).unwrap(), a.entered(7).unwrap()), (None, Some("acc".into())));
        let l = a.servers("acc").unwrap();
        assert_eq!((l.len(), l[0].token.as_str()), (1, "own"));
        assert_eq!(l[0].addresses, ["https://lan.plex.direct", "https://remote:443", "http://remote:80", "https://relay"]);
        assert_eq!(a.reachable(&l[0]).as_deref(), Some("https://remote:443"));
    }
    #[test] fn adult_libraries_start_switched_off() { assert_eq!(["Adult", "XXX movies", "Movies - 4K"].map(skip_by_default), [true, true, false]); }
}
