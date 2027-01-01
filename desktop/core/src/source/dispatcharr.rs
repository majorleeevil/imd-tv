//! Dispatcharr: channels and guide from the server's own M3U and XMLTV outputs (no login for either).
//! Of its REST API only the key check and channel list are here; server recording isn't ported.
use crate::{Error, Result, http::{Http, Req}, model::*, secrets::enc_query, source::PlaylistSource};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};

const BLOCKED: &str = "Dispatcharr's network access settings block this computer (Settings › Network Access › M3U/EPG)";

/// A typed address cut back to scheme://host[:port] (a pasted /output/m3u?… link, a trailing slash or no scheme).
pub fn dispatcharr_base(address: &str) -> String {
    let a = address.trim();
    let a = if a.contains("://") { a.to_string() } else { format!("http://{a}") };
    match url::Url::parse(&a) {
        Ok(mut u) if matches!(u.scheme(), "http" | "https") => {
            u.set_path("/");
            u.set_query(None);
            u.set_fragment(None);
            u.as_str().trim_end_matches('/').into()
        }
        _ => a.trim_end_matches('/').into(),
    }
}

/// The server's outputs read by an M3U source.
pub struct DispatcharrSource<S> { m3u: S }

impl<S: PlaylistSource> DispatcharrSource<S> {
    /// `m3u` makes the M3U source from the playlist address and the guide addresses.
    pub fn new(server: &str, m3u: impl FnOnce(String, Vec<String>) -> S) -> Self {
        let base = dispatcharr_base(server);
        Self { m3u: m3u(format!("{base}/output/m3u"), vec![format!("{base}/output/epg")]) }
    }
}

/// HTTP 403 from the outputs is the network access setting refusing this computer.
fn output<T>(r: Result<T>) -> Result<T> { r.map_err(|e| if e == Error::Http(403) { Error::data(BLOCKED) } else { e }) }

impl<S: PlaylistSource> PlaylistSource for DispatcharrSource<S> {
    fn live_categories(&self) -> Result<Vec<Category>> { output(self.m3u.live_categories()) }
    fn live_channels(&self) -> Result<Vec<Channel>> { output(self.m3u.live_channels()) }
    fn vod_categories(&self) -> Result<Vec<Category>> { output(self.m3u.vod_categories()) }
    fn movies(&self, arrived: &mut dyn FnMut(&[Movie])) -> Result<Vec<Movie>> { output(self.m3u.movies(arrived)) }
    fn movie_detail(&self, id: &str) -> Result<MovieDetail> { self.m3u.movie_detail(id) }
    fn series_categories(&self) -> Result<Vec<Category>> { output(self.m3u.series_categories()) }
    fn series(&self, arrived: &mut dyn FnMut(&[Series])) -> Result<Vec<Series>> { output(self.m3u.series(arrived)) }
    fn series_detail(&self, id: &str) -> Result<SeriesDetail> { self.m3u.series_detail(id) }
    fn epg_urls(&self) -> Vec<String> { self.m3u.epg_urls() }
    fn skipped(&self) -> usize { self.m3u.skipped() }
}

/// What a Dispatcharr API key may do: `Ok` = it may record on the server.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DispatcharrAccess { Ok, KeyRefused, NoRecordings, Unreachable }

/// A channel as the API knows it: `tvg_id` is its guide id (the M3U output may number channels instead).
#[derive(Clone, Debug, PartialEq)]
pub struct DispatcharrChannel { pub id: i64, pub tvg_id: Option<String> }

/// Dispatcharr's REST API. The key goes in a header, never an address or a log.
pub struct DispatcharrApi { base: String, key: String, http: Arc<Http> }

fn content(v: &Value) -> Option<String> {
    match v { Value::String(s) => Some(s.clone()), Value::Number(n) => Some(n.to_string()), Value::Bool(b) => Some(b.to_string()), _ => None }
}

impl DispatcharrApi {
    pub fn new(base: &str, key: &str, http: Arc<Http>) -> Self { Self { base: base.into(), key: key.into(), http } }

    fn call(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> { self.send("GET", path, query, None) }
    fn send(&self, how: &str, path: &str, query: &[(&str, &str)], body: Option<Value>) -> Result<Value> {
        let mut url = format!("{}/api/{path}", self.base);
        for (i, (k, v)) in query.iter().enumerate() { url += &format!("{}{}={}", if i == 0 { '?' } else { '&' }, enc_query(k), enc_query(v)); }
        let body = body.map(|b| b.to_string());
        // No redirects: they would carry X-API-Key to wherever one points.
        let a = self.http.send(&url, &Req { headers: &[("X-API-Key", &self.key), ("Accept", "application/json")], no_redirects: true,
            post: body.as_ref().map(|b| ("application/json", b.as_bytes())), delete: how == "DELETE", ..Default::default() })?;
        log::info!("Dispatcharr {how} /api/{path} → {}", a.status());
        if !(200..300).contains(&a.status()) { return Err(Error::Http(a.status())); }
        let body = a.text(64 << 20)?;
        Ok(if body.trim().is_empty() { Value::Null } else { serde_json::from_str(&body)? })
    }

    pub fn check(&self) -> DispatcharrAccess {
        let refused = |e: &Error| matches!(e, Error::Http(401 | 403));
        match self.call("accounts/users/me/", &[]) {
            Err(e) if refused(&e) => DispatcharrAccess::KeyRefused,
            Err(_) => DispatcharrAccess::Unreachable,
            Ok(_) => match self.call("channels/recordings/", &[]) {
                Ok(_) => DispatcharrAccess::Ok,
                Err(e) if refused(&e) => DispatcharrAccess::NoRecordings,
                Err(_) => DispatcharrAccess::Unreachable,
            },
        }
    }

    /// Channel uuid (the last part of its M3U stream link) → the API's channel.
    pub fn channel_ids(&self) -> Result<HashMap<String, DispatcharrChannel>> {
        let all = self.call("channels/channels/", &[])?;
        // Paged ({"results": […]}) or plain.
        let list = all.get("results").unwrap_or(&all).as_array();
        Ok(list.into_iter().flatten().filter_map(|c| {
            let id = c.get("id").and_then(content)?.parse::<i32>().ok()?;
            Some((c.get("uuid").and_then(content)?, DispatcharrChannel { id: id.into(), tvg_id: c.get("tvg_id").and_then(content) }))
        }).collect())
    }

    /// The new recording's id. Times in epoch milliseconds.
    pub fn record(&self, channel: i64, start: i64, end: i64) -> Result<i64> {
        let v = self.send("POST", "channels/recordings/", &[], Some(json!({ "channel": channel, "start_time": utc(start), "end_time": utc(end) })))?;
        v.get("id").and_then(Value::as_i64).ok_or_else(|| Error::data("The server gave no recording"))
    }
    pub fn recordings(&self) -> Result<Vec<ServerRecording>> {
        let all = self.call("channels/recordings/", &[])?;
        let time = |v: &Value, k: &str| chrono::DateTime::parse_from_rfc3339(v.get(k)?.as_str()?).ok().map(|t| t.timestamp_millis());
        Ok(all.get("results").unwrap_or(&all).as_array().into_iter().flatten().filter_map(|r| {
            let more = &r["custom_properties"];
            Some(ServerRecording { id: r.get("id")?.as_i64()?, channel: r.get("channel")?.as_i64()?, start: time(r, "start_time")?, end: time(r, "end_time")?, status: content(&more["status"]),
                title: content(&more["program"]["title"]), description: content(&more["program"]["description"]), channel_name: content(&more["channel"]["name"]).or_else(|| content(&more["channel_name"])) })
        }).collect())
    }
    pub fn delete(&self, id: i64) -> Result<()> { self.send("DELETE", &format!("channels/recordings/{id}/"), &[], None).map(|_| ()) }
    /// Ends a running recording; the server keeps what it saved.
    pub fn stop(&self, id: i64) -> Result<()> { self.send("POST", &format!("channels/recordings/{id}/stop/"), &[], Some(json!({}))).map(|_| ()) }
    pub fn series_rule(&self, tvg_id: &str, title: &str, channel: i64) -> Result<()> {
        self.send("POST", "channels/series-rules/", &[], Some(json!({ "tvg_id": tvg_id, "title": title, "title_mode": "exact", "mode": "all", "channel_id": channel })))?;
        self.send("POST", "channels/series-rules/evaluate/", &[], Some(json!({}))).map(|_| ())
    }
    pub fn remove_series_rule(&self, tvg_id: &str, title: &str) -> Result<()> { self.send("DELETE", "channels/series-rules/", &[("tvg_id", tvg_id), ("title", title)], None).map(|_| ()) }
    pub fn file_url(&self, id: i64) -> String { format!("{}/api/channels/recordings/{id}/file/", self.base) }
}

fn utc(ms: i64) -> String { chrono::DateTime::from_timestamp_millis(ms).unwrap_or_default().to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true) }

/// A recording on the server; times in epoch milliseconds.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerRecording { pub id: i64, pub channel: i64, pub start: i64, pub end: i64, pub status: Option<String>, pub title: Option<String>, pub description: Option<String>, pub channel_name: Option<String> }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::testing::{Answer, Server};
    use std::sync::Mutex;

    /// Stands in for the M3U source: asks for the playlist and keeps the addresses it was given.
    struct Fake { url: String, epg: Vec<String>, http: Http }
    impl Fake {
        fn ask<T: Default>(&self) -> Result<T> { self.http.get(&self.url, &Default::default()).map(|_| T::default()) }
    }
    impl PlaylistSource for Fake {
        fn live_categories(&self) -> Result<Vec<Category>> { self.ask() }
        fn live_channels(&self) -> Result<Vec<Channel>> { self.ask() }
        fn vod_categories(&self) -> Result<Vec<Category>> { self.ask() }
        fn movies(&self, _: &mut dyn FnMut(&[Movie])) -> Result<Vec<Movie>> { self.ask() }
        fn movie_detail(&self, _: &str) -> Result<MovieDetail> { self.ask() }
        fn series_categories(&self) -> Result<Vec<Category>> { self.ask() }
        fn series(&self, _: &mut dyn FnMut(&[Series])) -> Result<Vec<Series>> { self.ask() }
        fn series_detail(&self, _: &str) -> Result<SeriesDetail> { self.ask() }
        fn epg_urls(&self) -> Vec<String> { self.epg.clone() }
    }
    fn source(address: &str) -> DispatcharrSource<Fake> { DispatcharrSource::new(address, |url, epg| Fake { url, epg, http: Http::new() }) }

    #[test] fn base_is_cut_to_scheme_host_port() {
        assert_eq!(dispatcharr_base("http://10.0.0.5:9191/output/m3u?cachedlogos=false"), "http://10.0.0.5:9191");
        assert_eq!(dispatcharr_base("10.0.0.5:9191/"), "http://10.0.0.5:9191");
        assert_eq!(dispatcharr_base("https://tv.example.org/"), "https://tv.example.org");
        assert_eq!(dispatcharr_base("  http://10.0.0.5:9191  "), "http://10.0.0.5:9191");
    }

    #[test] fn channels_come_from_the_m3u_output() {
        let s = Server::new(|_, _| "".into());
        let src = source(&format!("{}/output/m3u?x=1", s.base));
        src.live_channels().unwrap();
        assert_eq!(src.epg_urls(), [format!("{}/output/epg", s.base)]);
        assert_eq!(*s.seen.lock().unwrap(), ["/output/m3u"]);
    }

    #[test] fn forbidden_output_is_blocked() {
        let s = Server::new(|_, _| Answer::status(403));
        let src = source(&s.base);
        for e in [src.live_channels().err(), src.live_categories().err(), src.movies(&mut |_| {}).err(), src.series(&mut |_| {}).err()] {
            assert_eq!(e.unwrap().to_string(), BLOCKED);
        }
        let s = Server::new(|_, _| Answer::status(500));
        assert_eq!(source(&s.base).live_channels().unwrap_err(), Error::Http(500));
    }

    fn api(answers: Vec<Answer>) -> (Server, DispatcharrApi, Arc<Mutex<Vec<String>>>) {
        let queue = Mutex::new(answers.into_iter());
        let heads = Arc::new(Mutex::new(vec![]));
        let h = heads.clone();
        let s = Server::new(move |_, head| { h.lock().unwrap().push(head.to_string()); queue.lock().unwrap().next().unwrap_or_else(|| Answer::status(500)) });
        let api = DispatcharrApi::new(&s.base, "k1", Arc::new(Http::new()));
        (s, api, heads)
    }

    #[test] fn every_call_sends_the_key_header() {
        let (s, api, heads) = api(vec![r#"{"id":1}"#.into(), "[]".into(), "[]".into()]);
        api.check();
        api.channel_ids().unwrap();
        assert_eq!(*s.seen.lock().unwrap(), ["/api/accounts/users/me/", "/api/channels/recordings/", "/api/channels/channels/"]);
        assert!(heads.lock().unwrap().iter().all(|h| h.contains("x-api-key: k1\r\n") && h.contains("accept: application/json")));
    }

    #[test] fn check_maps_401_and_403() {
        let (_s, a, _) = api(vec![Answer::status(401), r#"{"id":1}"#.into(), Answer::status(403), r#"{"id":1}"#.into(), "[]".into()]);
        assert_eq!([a.check(), a.check(), a.check()], [DispatcharrAccess::KeyRefused, DispatcharrAccess::NoRecordings, DispatcharrAccess::Ok]);
        assert_eq!(DispatcharrApi::new("http://127.0.0.1:1", "k1", Arc::new(Http::new())).check(), DispatcharrAccess::Unreachable);
    }

    #[test] fn channel_ids_reads_paged_or_plain_lists() {
        let (_s, a, _) = api(vec![
            r#"{"count":2,"results":[{"id":12,"uuid":"abc","tvg_id":"t1"},{"id":13,"uuid":"def","tvg_id":null},{"uuid":"no id"},7]}"#.into(),
            r#"[{"id":"14","uuid":"ghi"}]"#.into(),
        ]);
        let ch = |id, tvg: Option<&str>| DispatcharrChannel { id, tvg_id: tvg.map(Into::into) };
        assert_eq!(a.channel_ids().unwrap(), HashMap::from([("abc".into(), ch(12, Some("t1"))), ("def".into(), ch(13, None))]));
        assert_eq!(a.channel_ids().unwrap(), HashMap::from([("ghi".into(), ch(14, None))]));
    }

    #[test] fn a_redirect_is_not_followed_with_the_key() {
        let (s, a, _) = api(vec![Answer { headers: vec![("Location".into(), "/elsewhere".into())], ..Answer::status(302) }]);
        let e = a.channel_ids().unwrap_err();
        assert_eq!(e, Error::Http(302));
        assert_eq!(s.seen.lock().unwrap().len(), 1);
        assert!(!e.to_string().contains("k1"));
    }
}
