//! Jellyfin and Emby (the same questions with other headers, under /emby): signing in, and a server's film and series libraries as a playlist without live TV.
//! Saved links carry a stand-in for the token; pictures need none.
use super::*;
use crate::{Error, http::{Http, Req}, secrets::PASS_TOKEN};
use std::sync::{Arc, Mutex};

/// The address as typed (http:// optional, maybe copied from the web page's address bar) as what to ask.
pub fn jellyfin_base(typed: &str) -> String {
    let t = typed.trim().split('#').next().unwrap_or("");
    let t = t.find("/web/").or_else(|| t.strip_suffix("/web").map(str::len)).map_or(t, |i| &t[..i]).trim_end_matches('/');
    if t.contains("://") { t.into() } else { format!("http://{t}") }
}
/// "nas:8096" and "nas:8096/emby" both work.
pub fn emby_base(typed: &str) -> String { let b = jellyfin_base(typed); format!("{}/emby", b.strip_suffix("/emby").unwrap_or(&b)) }

/// What the server lists this app as.
pub fn auth_header(device_id: &str) -> String { format!("MediaBrowser Client=\"IMD TV\", Device=\"Desktop\", DeviceId=\"{device_id}\", Version=\"{}\"", env!("CARGO_PKG_VERSION")) }

#[derive(Clone)]
struct Asker { http: Arc<Http>, header: String, emby: bool }
impl Asker {
    fn send(&self, url: &str, token: Option<&str>, post: Option<&[u8]>, delete: bool) -> Result<crate::http::Response> {
        let signed = token.map_or(self.header.clone(), |t| format!("{}, Token=\"{t}\"", self.header));
        let mut h = vec![("Accept", "application/json")];
        if self.emby { h.push(("X-Emby-Authorization", &self.header)); if let Some(t) = token { h.push(("X-Emby-Token", t)); } } else { h.push(("Authorization", &signed)); }
        self.http.get(url, &Req { headers: &h, post: post.map(|b| ("application/json", b)), delete, ..Default::default() })
    }
}

/// Signed in: the token and the user it is for.
#[derive(Clone, PartialEq)]
pub struct SignedIn { pub token: String, pub user: String }
fn signed_in(v: Json) -> Result<SignedIn> { text(&v, "AccessToken").zip(text(&v["User"], "Id")).map(|(token, user)| SignedIn { token, user }).ok_or_else(|| Error::data("The server's answer to the sign-in couldn't be read")) }

/// A code approved in another signed-in Jellyfin app, or username and password. Emby has no codes.
pub struct Auth { ask: Asker }
impl Auth {
    pub fn new(http: Arc<Http>, device_id: &str, emby: bool) -> Self { Self { ask: Asker { http, header: auth_header(device_id), emby } } }
    /// Where the server really is ("nas:8096" may lead to https, and a redirected sign-in loses what it sends) and its name.
    pub fn resolve(&self, base: &str) -> Result<(String, String)> {
        let r = self.ask.send(&format!("{base}/System/Info/Public"), None, None, false)?;
        let at = r.url().split("/System/Info/Public").next().unwrap_or(base).to_string();
        Ok((at, text(&json(r)?, "ServerName").unwrap_or_else(|| if self.ask.emby { "Emby" } else { "Jellyfin" }.into())))
    }
    pub fn has_codes(&self, base: &str) -> bool { !self.ask.emby && self.ask.send(&format!("{base}/QuickConnect/Enabled"), None, None, false).and_then(json).is_ok_and(|v| v == true) }
    /// (the code to show, the secret to ask with)
    pub fn code(&self, base: &str) -> Result<(String, String)> { let v = json(self.ask.send(&format!("{base}/QuickConnect/Initiate"), None, Some(b""), false)?)?; text(&v, "Code").zip(text(&v, "Secret")).ok_or_else(|| Error::data("The server gave no code")) }
    /// Http(404): the code ran out.
    pub fn approved(&self, base: &str, secret: &str) -> Result<bool> { Ok(json(self.ask.send(&address(base, "/QuickConnect/Connect", &[("secret", secret)]), None, None, false)?)?["Authenticated"] == true) }
    fn post(&self, url: &str, body: Json) -> Result<SignedIn> { signed_in(json(self.ask.send(url, None, Some(body.to_string().as_bytes()), false)?)?) }
    pub fn with_code(&self, base: &str, secret: &str) -> Result<SignedIn> { self.post(&format!("{base}/Users/AuthenticateWithQuickConnect"), serde_json::json!({ "Secret": secret })) }
    pub fn with_password(&self, base: &str, user: &str, password: &str) -> Result<SignedIn> { self.post(&format!("{base}/Users/AuthenticateByName"), serde_json::json!({ "Username": user, "Pw": password })) }
    pub fn libraries(&self, base: &str, a: &SignedIn) -> Result<Vec<Category>> { Ok(libraries(&json(self.ask.send(&format!("{base}/Users/{}/Views", a.user), Some(&a.token), None, false)?)?)) }
}
fn libraries(v: &Json) -> Vec<Category> {
    list(v, "Items").iter().filter_map(|d| {
        let kind = match d["CollectionType"].as_str()? { "movies" => Kind::Movie, "tvshows" => Kind::Series, _ => return None };
        Some(Category { remote_id: text(d, "Id")?, name: text(d, "Name").unwrap_or_default(), kind })
    }).collect()
}

const PAGE: &str = "2000";
/// The server counts in ten-millionths of a second.
fn ms(v: &Json, k: &str) -> i64 { number(v, k).unwrap_or(0) / 10_000 }
fn secs(v: &Json) -> Option<i64> { number(v, "RunTimeTicks").map(|t| t / 10_000_000) }

pub struct JellyfinSource { base: String, token: String, user: String, skip: Vec<String>, ask: Asker, views: Mutex<Option<Vec<Category>>> }
impl JellyfinSource {
    pub fn new(base: &str, token: String, user: String, device_id: &str, skip: Vec<String>, http: Arc<Http>, emby: bool) -> Self {
        Self { base: base.trim().trim_end_matches('/').into(), token, user, skip, ask: Asker { http, header: auth_header(device_id), emby }, views: Default::default() }
    }
    fn get(&self, path: &str, q: &[(&str, &str)]) -> Result<Json> { json(self.ask.send(&address(&self.base, path, q), Some(&self.token), None, false)?) }
    fn views(&self, kind: Kind) -> Result<Vec<Category>> {
        let mut held = self.views.lock().unwrap_or_else(|e| e.into_inner());
        if held.is_none() { *held = Some(libraries(&self.get(&format!("/Users/{}/Views", self.user), &[])?)); }
        Ok(held.iter().flatten().filter(|c| c.kind == kind && !self.skip.contains(&c.remote_id)).cloned().collect())
    }
    fn all(&self, parent: &str, of: &str, since: Option<i64>, fetched: Fetched) -> Result<(Vec<Json>, usize)> {
        let path = format!("/Users/{}/Items", self.user);
        // Without the last one, a server that groups titles into collections lists the collection (which can't play) instead.
        let base = [("ParentId", parent), ("IncludeItemTypes", of), ("Recursive", "true"), ("CollapseBoxSetItems", "false")];
        let since = since.map(iso);
        let mut l: Vec<Json> = vec![];
        loop {
            let start = l.len().to_string();
            let mut q = base.to_vec();
            if let Some(t) = &since { q.push(("MinDateLastSaved", t)); }
            q.extend([("Fields", "DateCreated"), ("SortBy", "SortName"), ("EnableUserData", "false"), ("EnableImageTypes", "Primary"), ("ImageTypeLimit", "1"), ("StartIndex", start.as_str()), ("Limit", PAGE)]);
            let mut v = self.get(&path, &q)?;
            let total = number(&v, "TotalRecordCount").map(|n| n as usize);
            let Json::Array(got) = v["Items"].take() else { break };
            let none = got.is_empty();
            l.extend(got); // the next page starts after what came: a server may send fewer
            fetched(l.len(), total);
            if none || l.len() >= total.unwrap_or(0) { break; }
        }
        let total = if since.is_none() { l.len() } else { let mut q = base.to_vec(); q.push(("Limit", "0")); number(&self.get(&path, &q)?, "TotalRecordCount").unwrap_or(0) as usize };
        Ok((l, total))
    }
    fn stream(&self, id: &str) -> String { address(&self.base, &format!("/Videos/{id}/stream"), &[("static", "true"), ("api_key", PASS_TOKEN)]) }
    fn image(&self, i: &Json, w: &str) -> Option<String> { i["ImageTags"]["Primary"].as_str()?; Some(address(&self.base, &format!("/Items/{}/Images/Primary", text(i, "Id")?), &[("maxWidth", w)])) }
    fn backdrop(&self, i: &Json) -> Option<String> { if list(i, "BackdropImageTags").is_empty() { return None; } Some(address(&self.base, &format!("/Items/{}/Images/Backdrop", text(i, "Id")?), &[("maxWidth", "1280")])) }
    fn movie(&self, i: &Json, cat: Option<&str>) -> Option<Movie> {
        let id = text(i, "Id")?;
        Some(Movie { stream_url: Some(self.stream(&id)), remote_id: id, category_remote_id: cat.map(Into::into), name: text(i, "Name").unwrap_or_default(), poster: self.image(i, "300"), year: number(i, "ProductionYear"), rating: i["CommunityRating"].as_f64(), added: i["DateCreated"].as_str().and_then(when) })
    }
    fn one_series(&self, i: &Json, cat: Option<&str>) -> Option<Series> {
        Some(Series { remote_id: text(i, "Id")?, category_remote_id: cat.map(Into::into), name: text(i, "Name").unwrap_or_default(), poster: self.image(i, "300"), year: number(i, "ProductionYear"), rating: i["CommunityRating"].as_f64(), added: i["DateCreated"].as_str().and_then(when) })
    }
    fn item(&self, id: &str) -> Result<Json> { self.get(&format!("/Users/{}/Items/{id}", self.user), &[]) }
}
fn words(v: &Json, k: &str) -> Option<String> { joined(list(v, k).iter().filter_map(|s| Some(s.as_str()?.to_string()))) }

impl PlaylistSource for JellyfinSource {
    fn live_categories(&self) -> Result<Vec<Category>> { Ok(vec![]) }
    fn live_channels(&self) -> Result<Vec<Channel>> { Ok(vec![]) }
    fn epg_urls(&self) -> Vec<String> { vec![] }
    fn vod_categories(&self) -> Result<Vec<Category>> { self.views(Kind::Movie) }
    fn series_categories(&self) -> Result<Vec<Category>> { self.views(Kind::Series) }
    fn movies(&self, _: &mut dyn FnMut(&[Movie])) -> Result<Vec<Movie>> { whole(self.views(Kind::Movie)?, |c| self.movies_in(c, None, &|_, _| ())) }
    fn series(&self, _: &mut dyn FnMut(&[Series])) -> Result<Vec<Series>> { whole(self.views(Kind::Series)?, |c| self.series_in(c, None, &|_, _| ())) }
    fn movies_in(&self, cat: &str, since: Option<i64>, fetched: Fetched) -> Result<Option<Page<Movie>>> { let (l, total) = self.all(cat, "Movie", since, fetched)?; Ok(Some(Page { items: l.iter().filter_map(|i| self.movie(i, Some(cat))).collect(), total, changes_only: since.is_some() })) }
    fn series_in(&self, cat: &str, since: Option<i64>, fetched: Fetched) -> Result<Option<Page<Series>>> { let (l, total) = self.all(cat, "Series", since, fetched)?; Ok(Some(Page { items: l.iter().filter_map(|i| self.one_series(i, Some(cat))).collect(), total, changes_only: since.is_some() })) }

    fn movie_detail(&self, id: &str) -> Result<MovieDetail> {
        let m = self.item(id)?;
        let people = |of: &str, most| joined(list(&m, "People").iter().filter(|p| p["Type"] == of).take(most).filter_map(|p| text(p, "Name")));
        Ok(MovieDetail { movie: self.movie(&m, None).unwrap_or_default(), backdrop: self.backdrop(&m), plot: text(&m, "Overview"), genre: words(&m, "Genres"), director: people("Director", 99), cast: people("Actor", 6), duration_secs: secs(&m), height: number(&m, "Height") })
    }
    fn series_detail(&self, id: &str) -> Result<SeriesDetail> {
        let s = self.item(id)?;
        let l = self.get(&format!("/Shows/{id}/Episodes"), &[("UserId", &self.user), ("Fields", "Overview")])?;
        // "Virtual" ones are listed as missing: there is no file.
        let episodes = list(&l, "Items").iter().filter(|e| e["LocationType"] != "Virtual").filter_map(|e| { let id = text(e, "Id")?; Some(Episode { stream_url: self.stream(&id), remote_id: id, season: number(e, "ParentIndexNumber").unwrap_or(0), number: number(e, "IndexNumber").unwrap_or(0), title: text(e, "Name").unwrap_or_default(), plot: text(e, "Overview"), thumb: self.image(e, "400"), duration_secs: secs(e) }) }).collect();
        Ok(SeriesDetail { series: self.one_series(&s, None).unwrap_or_default(), backdrop: self.backdrop(&s), plot: text(&s, "Overview"), genre: words(&s, "Genres"), episodes })
    }
    fn resume_points(&self) -> Result<Vec<ResumePoint>> {
        let v = self.get(&format!("/Users/{}/Items/Resume", self.user), &[("IncludeItemTypes", "Movie,Episode"), ("Recursive", "true"), ("Fields", "RunTimeTicks"), ("EnableImages", "false")])?;
        Ok(list(&v, "Items").iter().filter_map(|i| {
            let (id, position_ms, duration_ms) = (text(i, "Id")?, ms(&i["UserData"], "PlaybackPositionTicks"), ms(i, "RunTimeTicks"));
            let at = i["UserData"]["LastPlayedDate"].as_str().and_then(when).unwrap_or(0);
            match i["Type"].as_str()? {
                _ if position_ms <= 0 => None,
                "Movie" => Some(ResumePoint { kind: Kind::Movie, remote_id: id, episode: String::new(), position_ms, duration_ms, at }),
                "Episode" => Some(ResumePoint { kind: Kind::Series, remote_id: text(i, "SeriesId")?, episode: id, position_ms, duration_ms, at }),
                _ => None,
            }
        }).collect())
    }
    /// Played or not, or a position kept as playing that was stopped, as the server's own apps say it.
    fn report(&self, r: &Report) -> Result<()> {
        let id = if r.episode.is_empty() { &r.remote_id } else { &r.episode };
        let played = format!("{}/Users/{}/PlayedItems/{id}", self.base, self.user);
        let t = Some(self.token.as_str());
        if r.watched { self.ask.send(&played, t, Some(b""), false) }
        else if r.position_ms > 0 { self.ask.send(&format!("{}/Sessions/Playing/Stopped", self.base), t, Some(serde_json::json!({ "ItemId": id, "PositionTicks": r.position_ms * 10_000 }).to_string().as_bytes()), false) }
        else { self.ask.send(&played, t, None, true) }.map(|_| ())
    }
    /// Jellyfin 10.10 and later: media segments; Emby: the chapters that start and end it.
    fn intro(&self, id: &str) -> Result<Option<(i64, i64)>> {
        let span = if self.ask.emby {
            let v = self.get(&format!("/Users/{}/Items/{id}", self.user), &[("Fields", "Chapters")])?;
            let at = |m: &str| list(&v, "Chapters").iter().find(|c| c["MarkerType"] == m).map(|c| ms(c, "StartPositionTicks"));
            at("IntroStart").zip(at("IntroEnd"))
        } else { list(&self.get(&format!("/MediaSegments/{id}"), &[("includeSegmentTypes", "Intro")])?, "Items").iter().find(|s| s["Type"] == "Intro").map(|s| (ms(s, "StartTicks"), ms(s, "EndTicks"))) };
        Ok(span.filter(|(a, b)| b > a))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{http::testing::*, secrets::{Login, with_login}};

    // As Jellyfin's demo server answers, shortened.
    fn film_page(start: usize) -> String {
        format!(r#"{{"TotalRecordCount":3,"Items":[{}]}}"#, (start..(start + 2).min(3)).map(|i| format!(r#"{{"Name":"Movie {i}","Id":"m{i}","DateCreated":"2019-11-04T03:08:41.0000000Z","CommunityRating":5.7,"ProductionYear":1976,"ImageTags":{}}}"#, if i == 2 { "{}" } else { r#"{"Primary":"a1"}"# })).collect::<Vec<_>>().join(","))
    }
    fn server() -> Server {
        Server::new(|p, all| {
            if !all.contains(r#"DeviceId="dev""#) || !all.contains(r#"Token="tok""#) { return Answer::status(401); }
            if !all.starts_with("GET") { return Answer::status(204); }
            let q = |k: &str| p.split(['?', '&']).find_map(|x| x.strip_prefix(k)?.strip_prefix('=')).unwrap_or("").to_string();
            match p.split('?').next().unwrap() {
                "/jf/MediaSegments/e1" => r#"{"Items":[{"Type":"Intro","StartTicks":50000000,"EndTicks":650000000}]}"#.into(),
                "/jf/Users/uid/Views" => r#"{"Items":[{"Id":"mv","Name":"Movies","CollectionType":"movies"},{"Id":"xx","Name":"Adult","CollectionType":"movies"},{"Id":"mu","Name":"Music","CollectionType":"music"},{"Id":"tv","Name":"Shows","CollectionType":"tvshows"}]}"#.into(),
                "/jf/Users/uid/Items/Resume" => r#"{"Items":[{"Id":"m0","Type":"Movie","RunTimeTicks":55842000000,"UserData":{"PlaybackPositionTicks":3000000000,"LastPlayedDate":"2026-11-22T21:00:00.0000000Z"}},
                    {"Id":"e1","Type":"Episode","SeriesId":"s1","RunTimeTicks":18963580000,"UserData":{"PlaybackPositionTicks":600000000,"LastPlayedDate":"2026-11-21T20:00:00Z"}},{"Id":"m1","Type":"Movie","UserData":{"PlaybackPositionTicks":0}}]}"#.into(),
                "/jf/Users/uid/Items" if q("ParentId") == "mv" && q("Limit") == "0" => r#"{"TotalRecordCount":9,"Items":[]}"#.into(),
                "/jf/Users/uid/Items" if q("ParentId") == "mv" && q("IncludeItemTypes") == "Movie" && q("CollapseBoxSetItems") == "false" => film_page(q("StartIndex").parse().unwrap()).into(),
                "/jf/Users/uid/Items" if q("ParentId") == "tv" => r#"{"TotalRecordCount":1,"Items":[{"Name":"Pioneer One","Id":"s1","ProductionYear":2010,"ImageTags":{"Primary":"b2"}}]}"#.into(),
                "/jf/Users/uid/Items/s1" => r#"{"Name":"Pioneer One","Id":"s1","Overview":"Plot","Genres":["Drama","Sci-Fi"],"BackdropImageTags":["bd"],"ImageTags":{}}"#.into(),
                "/jf/Users/uid/Items/m0" => r#"{"Name":"Movie 0","Id":"m0","Overview":"Bubble","Genres":["Drama"],"RunTimeTicks":55842000000,"Height":480,"People":[{"Name":"Randal Kleiser","Type":"Director"},{"Name":"John Travolta","Type":"Actor"}],"BackdropImageTags":[]}"#.into(),
                "/jf/Shows/s1/Episodes" => r#"{"Items":[{"Id":"e1","Name":"Earthfall","ParentIndexNumber":1,"IndexNumber":1,"RunTimeTicks":18963580000,"Overview":"Space","ImageTags":{"Primary":"x"},"LocationType":"FileSystem"},{"Id":"e2","Name":"Missing","ParentIndexNumber":1,"IndexNumber":2,"LocationType":"Virtual"}]}"#.into(),
                _ => Answer::status(404),
            }
        })
    }
    fn source(s: &Server) -> JellyfinSource { JellyfinSource::new(&format!("{}/jf/", s.base), "tok".into(), "uid".into(), "dev", vec!["xx".into()], Arc::new(Http::new()), false) }

    #[test] fn libraries_become_categories_without_skipped_ones() {
        let s = server(); let j = source(&s);
        assert_eq!(j.vod_categories().unwrap(), [Category { remote_id: "mv".into(), name: "Movies".into(), kind: Kind::Movie }]);
        assert_eq!(j.series_categories().unwrap()[0].remote_id, "tv");
    }
    #[test] fn films_come_in_pages_and_keep_the_token_out_of_links() {
        let s = server();
        let l = source(&s).movies(&mut |_| ()).unwrap();
        assert_eq!(l.iter().map(|m| m.remote_id.as_str()).collect::<Vec<_>>(), ["m0", "m1", "m2"]);
        let m = &l[0];
        assert_eq!((m.category_remote_id.as_deref(), m.added, m.rating, m.year), (Some("mv"), Some(1572836921000), Some(5.7), Some(1976)));
        assert!(!m.stream_url.as_ref().unwrap().contains("tok"));
        assert_eq!(with_login(m.stream_url.as_ref().unwrap(), Some(&Login::new("uid", "tok"))), format!("{}/jf/Videos/m0/stream?static=true&api_key=tok", s.base));
        assert_eq!((m.poster.clone(), l[2].poster.clone()), (Some(format!("{}/jf/Items/m0/Images/Primary?maxWidth=300", s.base)), None));
        let p = source(&s).movies_in("mv", Some(1_000), &|_, _| ()).unwrap().unwrap();
        assert_eq!((p.total, p.changes_only), (9, true));
        assert!(s.seen.lock().unwrap().iter().any(|p| p.contains("MinDateLastSaved=1970-01-01T00%3A00%3A01Z")));
    }
    #[test] fn details() {
        let s = server(); let j = source(&s);
        let d = j.series_detail("s1").unwrap();
        assert_eq!((d.plot.as_deref(), d.genre.as_deref(), d.backdrop, d.episodes.len()), (Some("Plot"), Some("Drama, Sci-Fi"), Some(format!("{}/jf/Items/s1/Images/Backdrop?maxWidth=1280", s.base)), 1));
        assert_eq!((d.episodes[0].duration_secs, d.episodes[0].plot.as_deref()), (Some(1896), Some("Space")));
        let m = j.movie_detail("m0").unwrap();
        assert_eq!((m.director.as_deref(), m.cast.as_deref(), m.duration_secs, m.height, m.backdrop), (Some("Randal Kleiser"), Some("John Travolta"), Some(5584), Some(480), None));
        assert_eq!(j.intro("e1").unwrap(), Some((5_000, 65_000)));
    }
    #[test] fn part_watched_titles_come_and_go() {
        let s = server(); let j = source(&s);
        assert_eq!(j.resume_points().unwrap(), [ResumePoint { kind: Kind::Movie, remote_id: "m0".into(), episode: "".into(), position_ms: 300_000, duration_ms: 5_584_200, at: when("2026-11-22T21:00:00Z").unwrap() },
            ResumePoint { kind: Kind::Series, remote_id: "s1".into(), episode: "e1".into(), position_ms: 60_000, duration_ms: 1_896_358, at: when("2026-11-21T20:00:00Z").unwrap() }]);
        let r = |position_ms, watched| Report { kind: Kind::Series, remote_id: "s1".into(), episode: "e1".into(), position_ms, duration_ms: 1, watched, title: "".into(), poster: None };
        for x in [r(60_000, false), r(0, true), r(0, false)] { j.report(&x).unwrap(); }
        assert_eq!(s.seen.lock().unwrap()[1..], ["/jf/Sessions/Playing/Stopped", "/jf/Users/uid/PlayedItems/e1", "/jf/Users/uid/PlayedItems/e1"]);
        assert_eq!(String::from_utf8_lossy(&s.bodies.lock().unwrap()[1]), r#"{"ItemId":"e1","PositionTicks":600000000}"#);
    }
    #[test] fn typed_addresses_are_tidied() {
        assert_eq!(["192.168.1.10:8096", " https://demo.jellyfin.org/stable/web/#/home.html ", "http://nas:8096/jf/", "http://nas/web"].map(jellyfin_base), ["http://192.168.1.10:8096", "https://demo.jellyfin.org/stable", "http://nas:8096/jf", "http://nas"]);
        assert_eq!(["nas:8096", "http://nas:8096/emby/", "https://e.example/web/index.html#!/home"].map(emby_base), ["http://nas:8096/emby", "http://nas:8096/emby", "https://e.example/emby"]);
    }
    #[test] fn emby_has_its_own_headers_and_chapters() {
        let s = Server::new(|p, all| {
            let l = all.to_lowercase();
            if !l.contains("x-emby-token: tok") || !l.contains("x-emby-authorization: mediabrowser") || l.contains("\r\nauthorization:") { return Answer::status(401); }
            match p.split('?').next().unwrap() { "/emby/Users/uid/Items/e1" => r#"{"Chapters":[{"StartPositionTicks":0,"MarkerType":"Chapter"},{"StartPositionTicks":300000000,"MarkerType":"IntroStart"},{"StartPositionTicks":900000000,"MarkerType":"IntroEnd"}]}"#.into(), _ => r#"{"Id":"e2"}"#.into() }
        });
        let e = JellyfinSource::new(&emby_base(&s.base), "tok".into(), "uid".into(), "dev", vec![], Arc::new(Http::new()), true);
        assert_eq!((e.intro("e1").unwrap(), e.intro("e2").unwrap()), (Some((30_000, 90_000)), None));
        assert!(!Auth::new(Arc::new(Http::new()), "dev", true).has_codes(&s.base));
    }
    #[test] fn signing_in() {
        let s = Server::new(|p, all| match p.split('?').next().unwrap() {
            "/jf/System/Info/Public" => r#"{"ServerName":"Home"}"#.into(),
            "/jf/QuickConnect/Enabled" => "true".into(),
            "/jf/QuickConnect/Initiate" => r#"{"Code":"123456","Secret":"sec"}"#.into(),
            "/jf/QuickConnect/Connect" if p.ends_with("secret=sec") => r#"{"Authenticated":true}"#.into(),
            "/jf/Users/AuthenticateWithQuickConnect" if all.ends_with(r#"{"Secret":"sec"}"#) => r#"{"AccessToken":"tok","User":{"Id":"uid"}}"#.into(),
            "/jf/Users/AuthenticateByName" if all.contains(r#""Pw":"good""#) => r#"{"AccessToken":"tok2","User":{"Id":"uid"}}"#.into(),
            "/jf/Users/AuthenticateByName" => Answer::status(401),
            _ => Answer::status(404),
        });
        let (a, b) = (Auth::new(Arc::new(Http::new()), "dev", false), format!("{}/jf", s.base));
        assert_eq!(a.resolve(&b).unwrap(), (b.clone(), "Home".into()));
        assert!(a.has_codes(&b));
        let (code, secret) = a.code(&b).unwrap();
        assert_eq!(code, "123456");
        assert!(a.approved(&b, &secret).unwrap());
        assert_eq!((a.with_code(&b, &secret).unwrap().token.as_str(), a.with_password(&b, "u", "good").unwrap().token.as_str()), ("tok", "tok2"));
        assert_eq!(a.with_password(&b, "u", "bad").err(), Some(Error::Http(401)));
    }
}
