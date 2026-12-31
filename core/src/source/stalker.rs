//! A Stalker (Ministra) portal as a playlist. Behaviour, requests and saved links are 1.5's: portals block a box that acts differently.
use crate::{Error, Result, http::{Http, Req, Response}, model::*, secrets::enc_query, source::PlaylistSource};
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use std::{collections::{HashMap, HashSet}, fmt, io::{BufReader, Read}, sync::{Arc, LazyLock, Mutex, atomic::{AtomicBool, Ordering::Relaxed}}, thread::sleep, time::Duration};

const MAG_AGENT: &str = "Mozilla/5.0 (QtEmbedded; U; Linux; C) AppleWebKit/533.3 (KHTML, like Gecko) MAG200 stbapp ver: 2 rev: 250 Safari/533.3";
const RATE_LIMIT_RETRIES: u32 = 6;
const PAGE_RETRIES: u64 = 3;
/// Far above any one answer; the full channel list is read as a stream instead.
const ANSWER_LIMIT: u64 = 64 << 20;

/// The box identity a portal knows the user by. Stored as username = MAC, password = "serial\ndeviceId[\ndeviceId2[\nmodel]]".
#[derive(Clone, Default, PartialEq)]
pub struct StalkerLogin { pub mac: String, pub serial: Option<String>, pub device_id: Option<String>, pub device_id2: Option<String>, pub model: Option<String> }

impl fmt::Debug for StalkerLogin { fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("StalkerLogin(…)") } }

impl StalkerLogin {
    pub fn from(username: Option<&str>, password: Option<&str>) -> Self {
        let mut parts = password.unwrap_or("").splitn(4, '\n').map(|s| Some(s.trim()).filter(|s| !s.is_empty()).map(String::from));
        let mut next = || parts.next().flatten();
        Self { mac: username.unwrap_or("").trim().to_uppercase(), serial: next(), device_id: next(), device_id2: next(), model: next() }
    }
    pub fn packed(&self) -> Option<String> {
        let mut v: Vec<&str> = [&self.serial, &self.device_id, &self.device_id2, &self.model].map(|s| s.as_deref().unwrap_or("").trim()).to_vec();
        while v.last() == Some(&"") { v.pop(); }
        (!v.is_empty()).then(|| v.join("\n"))
    }
}

fn regex(s: &str) -> regex::Regex { regex::Regex::new(s).expect("a fixed pattern") }

pub fn is_valid_mac(mac: &str) -> bool {
    static MAC: LazyLock<regex::Regex> = LazyLock::new(|| regex("^([0-9A-F]{2}:){5}[0-9A-F]{2}$"));
    MAC.is_match(&mac.trim().to_uppercase())
}

/// The portal root: what is left after the usual client paths (`/c/`, `/portal.php`, `/stalker_portal/…`).
pub fn portal_base(url: &str) -> String {
    let mut u = url.trim().trim_end_matches('/');
    for suffix in ["/c", "/portal.php", "/server/load.php", "/stalker_portal"] { u = u.strip_suffix(suffix).unwrap_or(u).trim_end_matches('/'); }
    u.to_string()
}

// Java's URLEncoder, as the TV app writes links and cookies.
fn form_enc(s: &str) -> String { url::form_urlencoded::byte_serialize(s.as_bytes()).collect() }

/// Saved links hold no token or MAC: `stalker://<providerId>/<itv|vod>?cmd=…[&series=n]`, resolved per play with create_link.
#[derive(Clone, Debug, PartialEq)]
pub struct StalkerLink { pub provider_id: i64, pub module: String, pub cmd: String, pub series: Option<i64> }

impl fmt::Display for StalkerLink {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "stalker://{}/{}?cmd={}", self.provider_id, self.module, form_enc(&self.cmd))?;
        match self.series { Some(n) => write!(f, "&series={n}"), None => Ok(()) }
    }
}

impl StalkerLink {
    pub fn parse(s: &str) -> Option<Self> {
        let rest = s.strip_prefix("stalker://")?;
        let provider_id = rest.split('/').next()?.parse().ok()?;
        let after = rest.split_once('/').map_or(rest, |(_, a)| a);
        let module = after.split('?').next()?.to_string();
        let q: HashMap<_, _> = url::form_urlencoded::parse(rest.split_once('?').map_or("", |(_, q)| q).as_bytes()).into_owned().collect();
        Some(Self { provider_id, module, cmd: q.get("cmd")?.clone(), series: q.get("series").and_then(|v| int(v)) })
    }
}

pub fn is_stalker_link(s: &str) -> bool { s.starts_with("stalker://") }

/// `ffmpeg http://…` / `auto http://…` → the address.
fn cmd_url(cmd: &str) -> Option<String> {
    static STREAM: LazyLock<regex::Regex> = LazyLock::new(|| regex(r"(?:^|[ \t\n\x0B\x0C\r])((?:https?|rtmp|rtsp|udp)://[^ \t\n\x0B\x0C\r]+)"));
    Some(STREAM.captures(cmd.trim())?[1].to_string())
}

/// Some portals' create_link leaves the stream number out (`…&stream=&…`), which their server refuses: it's in the channel's own cmd.
fn with_stream_id(url: &str, cmd: &str) -> String {
    static ID: LazyLock<regex::Regex> = LazyLock::new(|| regex(r"[?&]stream=([^& \t\n\x0B\x0C\r]+)"));
    static EMPTY: LazyLock<fancy_regex::Regex> = LazyLock::new(|| fancy_regex::Regex::new(r"([?&]stream=)(?=&|$)").expect("a fixed pattern"));
    let Some(id) = ID.captures(cmd).map(|c| c[1].to_string()) else { return url.into() };
    EMPTY.replace_all(url, |c: &fancy_regex::Captures<'_, str>| format!("{}{id}", &c[1])).into_owned()
}

/// Text of a string, number or true/false; portals mix them. None for empty, "null", null, lists and objects.
fn text(v: &Value) -> Option<String> {
    let s = match v { Value::String(s) => s.trim().to_string(), Value::Number(n) => n.to_string(), Value::Bool(b) => b.to_string(), _ => return None };
    Some(s).filter(|s| !s.is_empty() && s != "null")
}
fn field(o: &Value, name: &str) -> Option<String> { o.get(name).and_then(text) }
fn int(s: &str) -> Option<i64> { s.parse::<i32>().ok().map(i64::from) }
fn int_field(o: &Value, name: &str) -> Option<i64> { field(o, name).and_then(|s| int(&s)) }
fn objects(v: Option<&Value>) -> Vec<Value> { v.and_then(Value::as_array).into_iter().flatten().filter(|v| v.is_object()).cloned().collect() }
/// A list answer: plain, or `{"data":[…]}`.
fn list(js: &Value) -> Vec<Value> { objects(if js.is_array() { Some(js) } else { js.get("data") }) }

/// A film's cmd; newer portals list films without one, and take this form of the film's id instead.
fn vod_cmd(row: &Value) -> Option<String> { field(row, "cmd").or_else(|| field(row, "id").map(|id| format!("/media/{id}.mpg"))) }

/// Milliseconds to wait after a 429: the portal's Retry-After (seconds, up to 60) or 2, 4, 8… s.
fn rate_limit_wait(retry_after: Option<&str>, attempt: u32) -> u64 {
    retry_after.and_then(|s| s.trim().parse::<i64>().ok()).map_or(2000 << attempt.min(4), |s| s.clamp(1, 60) as u64 * 1000)
}

fn year_of(s: &str) -> Option<i64> {
    let y: String = s.trim_start().chars().take(4).collect();
    (y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit())).then(|| y.parse().ok())?
}
fn number(s: &str) -> Option<f64> { s.starts_with(|c: char| c.is_ascii_digit() || "-+.".contains(c)).then(|| s.parse().ok())? }
/// "2024-05-01 18:30:00", portal time taken as UTC: only the order matters.
fn added_ms(s: &str) -> Option<i64> {
    let s = s.trim().replace(' ', "T");
    let at = chrono::NaiveDateTime::parse_from_str(&s, "%Y-%m-%dT%H:%M:%S%.f").or_else(|_| chrono::NaiveDateTime::parse_from_str(&s, "%Y-%m-%dT%H:%M")).ok()?;
    Some(at.and_utc().timestamp() * 1000)
}

/// GET with redirects followed here: as the TV app does, the token stays only on the same server. Also returns where it ended.
fn get(http: &Http, url: &str, headers: &[(&str, &str)], agent: &str) -> Result<(url::Url, Response)> {
    let mut at = url::Url::parse(url.trim()).map_err(|_| Error::data("That isn't a web address"))?;
    let start = at.origin();
    for _ in 0..=20 {
        let sent: Vec<_> = headers.iter().copied().filter(|(k, _)| *k != "Authorization" || at.origin() == start).collect();
        let a = http.send(at.as_str(), &Req { user_agent: Some(agent), headers: &sent, no_redirects: true, ..Default::default() })?;
        let next = matches!(a.status(), 301 | 302 | 303 | 307 | 308).then(|| a.header("Location").and_then(|l| at.join(l).ok())).flatten();
        match next { Some(n) => at = n, None => return Ok((at, a)) }
    }
    Err(Error::net("The portal kept sending the app elsewhere"))
}

enum Fail { Expired, Other(Error) }
impl From<Error> for Fail { fn from(e: Error) -> Self { Self::Other(e) } }

/// The portal couldn't be reached or answered with an HTTP error (the TV app's IOException).
fn lost(e: &Error) -> bool { matches!(e, Error::Net(_) | Error::Http(_)) }

fn removed() -> Error { Error::data("This playlist was removed") }
fn refused_mac() -> Error { Error::data("The portal didn't accept this MAC address") }

fn read_js(a: Response) -> std::result::Result<Value, Fail> {
    let body = a.text(ANSWER_LIMIT)?;
    if body.contains("Authorization failed") { return Err(Fail::Expired); }
    // HTML or text: not (or no longer) logged in.
    match serde_json::from_str(body.trim_start_matches('\u{feff}')) {
        Ok(Value::Object(mut o)) => Ok(o.remove("js").unwrap_or(Value::Null)),
        _ => Err(Fail::Expired),
    }
}

/// One get_all_channels row: only what a [`Channel`] needs, so a 50k-channel portal stays small in memory.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Row {
    #[serde(deserialize_with = "lenient")] id: Option<String>,
    #[serde(deserialize_with = "lenient")] name: Option<String>,
    #[serde(deserialize_with = "lenient")] cmd: Option<String>,
    #[serde(rename = "tv_genre_id", deserialize_with = "lenient")] genre: Option<String>,
    #[serde(deserialize_with = "lenient")] logo: Option<String>,
    #[serde(deserialize_with = "lenient")] number: Option<String>,
    #[serde(rename = "xmltv_id", deserialize_with = "lenient")] xmltv_id: Option<String>,
}
fn lenient<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<String>, D::Error> { Ok(text(&Value::deserialize(d)?)) }
#[derive(Deserialize)]
struct AllChannels { #[serde(default)] js: Option<AllRows> }
#[derive(Deserialize, Default)]
struct AllRows { #[serde(default)] data: Vec<Row> }

/// Read straight from the stream: a big portal's list as one string and JSON tree took 200+ MB. Another shape: empty.
fn read_all(a: Response) -> std::result::Result<Vec<Row>, Fail> {
    let mut body = a.reader();
    let mut head = Vec::new();
    (&mut body).take(256).read_to_end(&mut head).map_err(Error::from)?;
    if head.starts_with("\u{feff}".as_bytes()) { head.drain(..3); }
    let start = String::from_utf8_lossy(&head);
    if !start.trim_start().starts_with('{') || start.contains("Authorization failed") { return Err(Fail::Expired); }
    match serde_json::from_reader::<_, AllChannels>(BufReader::new(head.as_slice().chain(body))) {
        Ok(all) => Ok(all.js.unwrap_or_default().data),
        Err(e) if e.is_io() => Err(Error::from(std::io::Error::from(e)).into()),
        Err(_) => Ok(vec![]),
    }
}

/// One portal session: finds the endpoint, handshakes, and handshakes again once when the token stops working.
pub struct StalkerClient {
    portal_url: String,
    login: StalkerLogin,
    http: Arc<Http>,
    pub agent: String,
    /// Where the portal is: the typed address, or where that one forwards to.
    base: Mutex<String>,
    /// (endpoint, token)
    session: Mutex<Option<(String, String)>>,
    pace: Mutex<()>,
    /// (milliseconds between list pages once the portal has said "too many requests", paused until)
    slow: Mutex<(i64, i64)>,
}

impl StalkerClient {
    pub fn new(portal_url: &str, login: StalkerLogin, http: Arc<Http>, user_agent: Option<&str>) -> Self {
        Self { portal_url: portal_url.into(), login, http, agent: user_agent.unwrap_or(MAG_AGENT).into(), base: Mutex::new(portal_base(portal_url)), session: Mutex::new(None), pace: Mutex::new(()), slow: Mutex::new((0, 0)) }
    }

    pub fn base(&self) -> String { self.base.lock().unwrap().clone() }

    /// The `js` part of the answer to `params` (type, action, …).
    pub fn call(&self, params: &[(&str, &str)]) -> Result<Value> { self.call_with(params, read_js) }

    /// Every live channel in one answer; empty when the portal doesn't offer that (callers then page per genre).
    fn all_channels(&self) -> Result<Vec<Row>> { self.call_with(&[("type", "itv"), ("action", "get_all_channels")], read_all) }

    fn call_with<T>(&self, params: &[(&str, &str)], read: fn(Response) -> std::result::Result<T, Fail>) -> Result<T> {
        let (ep, token) = self.session(None)?;
        match self.request(&ep, Some(&token), params, read) {
            Ok(v) => Ok(v),
            Err(Fail::Other(e)) => Err(e),
            // The token ran out or the portal restarted: one fresh login, then give up.
            Err(Fail::Expired) => {
                let (ep, token) = self.session(Some(&token))?;
                self.request(&ep, Some(&token), params, read).map_err(|f| match f {
                    Fail::Expired => Error::data("The portal stopped accepting this box. Check the MAC address."),
                    Fail::Other(e) => e,
                })
            }
        }
    }

    /// The current session, or a new one if there is none or `stale` is the token that just failed.
    fn session(&self, stale: Option<&str>) -> Result<(String, String)> {
        let mut s = self.session.lock().unwrap();
        if let Some(now) = s.as_ref().filter(|(_, t)| Some(t.as_str()) != stale) { return Ok(now.clone()); }
        let new = self.handshake()?;
        *s = Some(new.clone());
        Ok(new)
    }

    fn handshake(&self) -> Result<(String, String)> {
        let base = self.base();
        let web = |u: &url::Url| matches!(u.scheme(), "http" | "https");
        if !url::Url::parse(&base).is_ok_and(|u| web(&u)) { return Err(Error::data("Enter the portal address, e.g. http://portal.example.com/c/")); }
        if let Some(found) = self.handshake_at(&base)? { return Ok(found); }
        let none = |at: &str| Error::data(format!("No Stalker portal found at {}", shown(at)));
        let Some(to) = self.forwarded_to() else { return Err(none(&base)) };
        *self.base.lock().unwrap() = to.clone();
        self.handshake_at(&to)?.ok_or_else(|| none(&to))
    }

    /// The portal root a web forwarder sends the typed address to, when that is somewhere else: forwarders answer every
    /// path with the real portal's start page, so only its final address tells where the portal is.
    fn forwarded_to(&self) -> Option<String> {
        let (mut page, _) = get(&self.http, &self.portal_url, &[], &self.agent).ok()?;
        page.set_query(None);
        page.set_fragment(None);
        if page.path_segments()?.next_back()?.contains('.') { page.path_segments_mut().ok()?.pop().push(""); }
        Some(portal_base(page.as_str())).filter(|to| *to != self.base())
    }

    /// None when no endpoint there is a portal.
    fn handshake_at(&self, base: &str) -> Result<Option<(String, String)>> {
        let mut unreachable = None;
        for path in ["/portal.php", "/server/load.php", "/stalker_portal/server/load.php"] {
            let ep = format!("{base}{path}");
            let js = match self.request(&ep, None, &[("type", "stb"), ("action", "handshake"), ("token", ""), ("prehash", "0")], read_js) {
                Ok(js) => js,
                Err(Fail::Expired | Fail::Other(Error::Http(_))) => { unreachable = None; continue; }
                Err(Fail::Other(e @ Error::Net(_))) => { unreachable = Some(e); continue; }
                Err(Fail::Other(e)) => return Err(e),
            };
            let Some(token) = field(&js, "token") else { continue };
            self.profile(&ep, &token)?;
            return Ok(Some((ep, token)));
        }
        match unreachable { Some(e) => Err(Error::data(format!("Couldn't reach the portal: {e}"))), None => Ok(None) }
    }

    fn profile(&self, ep: &str, token: &str) -> Result<()> {
        let l = &self.login;
        let id = l.device_id.as_deref().unwrap_or("");
        let js = self.request(ep, Some(token), &[("type", "stb"), ("action", "get_profile"), ("hd", "1"),
            ("ver", "ImageDescription: 0.2.18-r23-250; ImageDate: Wed Aug 29 10:49:53 EEST 2018; PORTAL version: 5.6.2; API Version: JS API version: 343; STB API version: 146; Player Engine version: 0x58c"),
            ("num_banks", "2"), ("sn", l.serial.as_deref().unwrap_or("")), ("stb_type", l.model.as_deref().unwrap_or("MAG250")), ("image_version", "218"), ("video_out", "hdmi"),
            ("device_id", id), ("device_id2", l.device_id2.as_deref().unwrap_or(id)), ("signature", ""), ("auth_second_step", "1"), ("hw_version", "1.7-BD-00"), ("not_valid_token", "0")], read_js)
            .map_err(|f| match f { Fail::Expired => refused_mac(), Fail::Other(e) => e })?;
        if !js.is_object() { return Err(refused_mac()); }
        let said = field(&js, "block_msg").or_else(|| field(&js, "msg").filter(|_| field(&js, "id").is_none()));
        let Some(said) = said else { return Ok(()) };
        let said = regex("<[^>]*>").replace_all(&said, " ").into_owned();
        let said = regex(r"[ \t\n\x0B\x0C\r]+").replace_all(&said, " ");
        // Refused with no serial typed: many portals tie the MAC to one, and the form has the fields.
        let more = if l.serial.is_none() { "\nIt may also need this box's serial number and device ID. Copy them from the app or box where the portal works." } else { "" };
        Err(Error::data(format!("Portal: {}{more}", said.trim())))
    }

    fn request<T>(&self, ep: &str, token: Option<&str>, params: &[(&str, &str)], read: fn(Response) -> std::result::Result<T, Fail>) -> std::result::Result<T, Fail> {
        let query: Vec<String> = params.iter().chain(&[("JsHttpRequest", "1-xml")]).map(|(k, v)| format!("{}={}", enc_query(k), enc_query(v))).collect();
        let url = format!("{ep}{}{}", if ep.contains('?') { '&' } else { '?' }, query.join("&"));
        let user_agent = format!("Model: {}; Link: WiFi", self.login.model.as_deref().unwrap_or("MAG250"));
        let referer = format!("{}/c/", self.base());
        let zone = iana_time_zone::get_timezone().unwrap_or_else(|_| "GMT".into());
        let cookie = format!("mac={}; stb_lang=en; timezone={}", form_enc(&self.login.mac), form_enc(&zone));
        let bearer = token.map(|t| format!("Bearer {t}"));
        let mut headers = vec![("X-User-Agent", user_agent.as_str()), ("Referer", &referer), ("Cookie", &cookie)];
        if let Some(b) = &bearer { headers.push(("Authorization", b)); }
        let mut attempt = 0;
        loop {
            let (_, a) = get(&self.http, &url, &headers, &self.agent)?;
            match a.status() {
                401 | 403 => return Err(Fail::Expired),
                // "Too many requests": back off and ask again instead of failing the whole import.
                429 if attempt < RATE_LIMIT_RETRIES => {
                    let wait = self.slow_down(rate_limit_wait(a.header("Retry-After"), attempt) as i64);
                    drop(a);
                    sleep(Duration::from_millis(wait as u64));
                    attempt += 1;
                }
                200..300 => return read(a),
                code => return Err(Error::Http(code).into()),
            }
        }
    }

    /// A 429 slows every list page down from then on, not only the one refused.
    fn slow_down(&self, wait: i64) -> i64 {
        let now = crate::now_ms();
        let mut s = self.slow.lock().unwrap();
        if now >= s.1 { s.0 = (s.0 * 2).clamp(250, 2000); } // once per pause, however many pages were refused together
        s.1 = s.1.max(now + wait);
        s.1 - now
    }

    fn page(&self, params: &[(&str, &str)], p: i64) -> Result<Value> {
        if self.slow.lock().unwrap().0 > 0 {
            let _one_at_a_time = self.pace.lock().unwrap();
            let (gap, until) = *self.slow.lock().unwrap();
            sleep(Duration::from_millis(gap.max(until - crate::now_ms()) as u64));
        }
        let p_text = p.to_string();
        let mut all = params.to_vec();
        all.extend([("action", "get_ordered_list"), ("p", &p_text)]);
        // One dropped connection among thousands of pages lost the whole film list: the page is asked again first.
        let mut tries = 0;
        loop {
            match self.call(&all) {
                Err(e) if lost(&e) && tries < PAGE_RETRIES => {
                    tries += 1;
                    log::warn!("Stalker page {p}: {e}, asking again");
                    sleep(Duration::from_secs(tries));
                }
                x => return x,
            }
        }
    }

    /// Every row of a paged `get_ordered_list`, four pages at a time (one by one after a 429).
    fn paged(&self, params: &[(&str, &str)], arrived: &mut dyn FnMut(&[Value])) -> Result<Vec<Value>> {
        let first = self.page(params, 1)?;
        if !first.is_object() { return Ok(vec![]); }
        let mut rows = list_data(&first);
        arrived(&rows);
        let Some(per_page) = int_field(&first, "max_page_items").filter(|n| *n > 0).or(Some(rows.len() as i64).filter(|n| *n > 0)) else { return Ok(rows) };
        let Some(total) = int_field(&first, "total_items") else { return Ok(rows) };
        let pages = (total + per_page - 1) / per_page;
        // shortcut: the whole VOD list is imported (portals give 10–20 rows a page); load per category on demand if that is too slow.
        for from in (2..=pages).step_by(4) {
            let got = std::thread::scope(|s| {
                let asked: Vec<_> = (from..=pages.min(from + 3)).map(|p| s.spawn(move || self.page(params, p))).collect();
                asked.into_iter().map(|t| t.join().expect("a page thread").map(|v| list_data(&v))).collect::<Result<Vec<_>>>()
            })?;
            let ran_out = got.iter().any(Vec::is_empty);
            let got = got.concat();
            arrived(&got);
            rows.extend(got);
            if ran_out { break; }
        }
        Ok(rows)
    }

    /// create_link: the address to play for a saved link.
    pub fn create_link(&self, link: &StalkerLink) -> Result<String> {
        let series = link.series.map(|n| n.to_string()).unwrap_or_default();
        let js = match self.call(&[("type", &link.module), ("action", "create_link"), ("cmd", &link.cmd), ("series", &series), ("forced_storage", "undefined"), ("disable_ad", "0"), ("download", "0")]) {
            Ok(js) => js,
            Err(e) if lost(&e) => { log::warn!("Stalker create_link failed: {e}"); Value::Null }
            Err(e) => return Err(e),
        };
        if let Some(url) = field(&js, "cmd").and_then(|c| cmd_url(&c)) { return Ok(with_stream_id(&url, &link.cmd)); }
        log::warn!("Stalker create_link ({}): no link", link.module);
        // Some portals' cmd is already the stream.
        cmd_url(&link.cmd).filter(|u| !u.contains("localhost")).ok_or_else(|| Error::data("The portal didn't give a stream link for this item"))
    }

    /// The real stream address for a saved link, with the portal's user agent on it; other links come back unchanged.
    fn resolve(&self, stream_url: &str) -> Result<String> {
        let Some(link) = StalkerLink::parse(stream_url) else { return Ok(stream_url.into()) };
        let url = self.create_link(&link)?;
        Ok(format!("{url}|User-Agent={}", form_enc(&self.agent).replace('+', "%20")))
    }
}

/// An address without any login in it, for a message.
fn shown(address: &str) -> String {
    let Ok(mut u) = url::Url::parse(address) else { return address.into() };
    if u.username().is_empty() && u.password().is_none() && u.query().is_none() { return address.into(); }
    let _ = u.set_username("");
    let _ = u.set_password(None);
    u.set_query(None);
    u.to_string()
}

fn list_data(page: &Value) -> Vec<Value> { objects(page.get("data")) }

fn categories(js: &Value, kind: Kind) -> Vec<Category> {
    list(js).iter().filter_map(|c| {
        let id = field(c, "id").filter(|id| id != "*")?;
        Some(Category { name: field(c, "title").unwrap_or_else(|| id.clone()), remote_id: id, kind })
    }).collect()
}


struct Vod { movies: Vec<Movie>, series: Vec<Series>, series_categories: Vec<Category> }
#[derive(Default)]
struct VodCache { categories: Option<Vec<Category>>, all: Option<Arc<Vod>> }

/// A portal as a playlist. One instance per sync.
pub struct StalkerSource {
    provider_id: i64,
    client: Arc<StalkerClient>,
    /// Movies switched off for this playlist: the film pages are then read only if its series are in them.
    movies_off: bool,
    vod: Mutex<VodCache>,
    /// Part of the channels, or of the series, couldn't be asked for.
    missed: [AtomicBool; 2],
}

impl StalkerSource {
    pub fn new(provider_id: i64, client: Arc<StalkerClient>, movies_off: bool) -> Self { Self { provider_id, client, movies_off, vod: Default::default(), missed: Default::default() } }

    fn miss(&self, kind: Kind, e: &Error) { log::info!("Stalker: part of the {} list wasn't given: {e}", kind.name()); if e.passing() { self.missed[(kind == Kind::Series) as usize].store(true, Relaxed); } }
    /// Older portals lack some modules: then there is nothing from them.
    fn optional<T>(&self, r: Result<Vec<T>>) -> Result<Vec<T>> {
        match r { Err(e) if !matches!(e, Error::Data(_) | Error::Cancelled) => { self.miss(Kind::Series, &e); Ok(vec![]) } x => x }
    }

    /// For play time; see [`StalkerLinks`] when only the saved link is at hand.
    pub fn resolve(&self, stream_url: &str) -> Result<String> { self.client.resolve(stream_url) }

    fn link(&self, module: &str, cmd: &str, series: Option<i64>) -> String { StalkerLink { provider_id: self.provider_id, module: module.into(), cmd: cmd.into(), series }.to_string() }

    fn logo(&self, s: Option<String>) -> Option<String> {
        let s = s?;
        if s.starts_with("http") { return Some(s); }
        if !s.starts_with('/') { return None; }
        url::Url::parse(&self.client.base()).ok()?.join(&s).ok().map(Into::into)
    }

    fn genre(&self, id: &str) -> Result<Vec<Row>> {
        Ok(self.client.paged(&[("type", "itv"), ("genre", id)], &mut |_| {})?.iter().map(|r| Row {
            id: field(r, "id"), name: field(r, "name"), cmd: field(r, "cmd"), genre: field(r, "tv_genre_id").or_else(|| Some(id.into())),
            logo: field(r, "logo"), number: field(r, "number"), xmltv_id: field(r, "xmltv_id"),
        }).collect())
    }

    /// Some portals leave censored genres out of get_all_channels and only give them per genre: each empty one is asked once.
    fn left_out(&self, all: &[Row], genres: &[String]) -> Vec<Row> {
        let have: HashSet<&String> = all.iter().filter_map(|r| r.genre.as_ref()).collect();
        let mut seen: HashSet<String> = all.iter().filter_map(|r| r.id.clone()).collect();
        // shortcut: at most 40 empty genres asked, so a portal full of empty ones isn't hit hundreds of times; raise if one needs more.
        let found: Vec<Row> = genres.iter().filter(|g| !have.contains(g)).take(40).flat_map(|g| self.genre(g).map_err(|e| self.miss(Kind::Live, &e)).unwrap_or_default())
            .filter(|r| r.id.as_ref().is_some_and(|id| seen.insert(id.clone()))).collect();
        if !found.is_empty() { log::info!("Stalker: {} live channels only given per genre", found.len()); }
        found
    }

    fn vod_cats(&self, cache: &mut VodCache) -> Result<Vec<Category>> {
        if let Some(c) = &cache.categories { return Ok(c.clone()); }
        let c = categories(&self.client.call(&[("type", "vod"), ("action", "get_categories")])?, Kind::Movie);
        cache.categories = Some(c.clone());
        Ok(c)
    }

    /// The film lists once per instance: movies and the old-style series (is_series=1) come from the same pages.
    fn vod(&self, arrived: &mut dyn FnMut(&[Movie])) -> Result<Arc<Vod>> {
        let mut cache = self.vod.lock().unwrap();
        if let Some(v) = &cache.all { return Ok(v.clone()); }
        let (mut movies, mut series, mut series_categories) = (Vec::new(), Vec::new(), Vec::new());
        for c in self.vod_cats(&mut cache)? {
            self.client.paged(&[("type", "vod"), ("category", &c.remote_id), ("sortby", "added")], &mut |rows| {
                let had = movies.len();
                for r in rows {
                    let Some(id) = field(r, "id") else { continue };
                    let name = field(r, "name").or_else(|| field(r, "o_name")).unwrap_or_else(|| id.clone());
                    let poster = self.logo(field(r, "screenshot_uri"));
                    let year = field(r, "year").and_then(|s| year_of(&s));
                    let rating = field(r, "rating_imdb").and_then(|s| number(&s));
                    let added = field(r, "added").and_then(|s| added_ms(&s));
                    if field(r, "is_series").as_deref() == Some("1") {
                        let cat = format!("vod:{}", c.remote_id);
                        series.push(Series { remote_id: format!("vod:{id}"), category_remote_id: Some(cat.clone()), name, poster, year, rating, added });
                        let cat = Category { remote_id: cat, name: c.name.clone(), kind: Kind::Series };
                        if !series_categories.contains(&cat) { series_categories.push(cat); }
                    } else {
                        let Some(cmd) = vod_cmd(r) else { continue };
                        movies.push(Movie { remote_id: id, category_remote_id: Some(c.remote_id.clone()), name, poster, year, rating, stream_url: Some(self.link("vod", &cmd, None)), added });
                    }
                }
                if movies.len() > had { arrived(&movies[had..]); }
            })?;
        }
        let all = Arc::new(Vod { movies, series, series_categories });
        cache.all = Some(all.clone());
        Ok(all)
    }

    fn own_series_categories(&self) -> Result<Vec<Category>> {
        self.optional(self.client.call(&[("type", "series"), ("action", "get_categories")]).map(|js| categories(&js, Kind::Series)))
    }

    /// Series mixed into the film pages; with Movies off and a series module, not worth reading every film for.
    fn vod_for_series(&self, own: &[Category]) -> Result<Option<Arc<Vod>>> {
        if self.movies_off && !own.is_empty() { return Ok(None); }
        self.vod(&mut |_| {}).map(Some)
    }

    fn series_row(&self, c: &Category, r: &Value) -> Option<Series> {
        let id = field(r, "id")?;
        Some(Series {
            name: field(r, "name").unwrap_or_else(|| id.clone()), remote_id: id, category_remote_id: Some(c.remote_id.clone()),
            poster: self.logo(field(r, "screenshot_uri")), year: field(r, "year").and_then(|s| year_of(&s)), rating: field(r, "rating_imdb").and_then(|s| number(&s)), added: None,
        })
    }
}

impl PlaylistSource for StalkerSource {
    fn live_categories(&self) -> Result<Vec<Category>> {
        Ok(categories(&self.client.call(&[("type", "itv"), ("action", "get_genres")])?, Kind::Live))
    }

    fn live_channels(&self) -> Result<Vec<Channel>> {
        let all = match self.client.all_channels() { Err(e) if lost(&e) => vec![], x => x? };
        let genres: Vec<String> = self.live_categories()?.into_iter().map(|c| c.remote_id).collect();
        let rows = if all.is_empty() {
            genres.iter().map(|g| self.genre(g)).collect::<Result<Vec<_>>>()?.into_iter().flatten().collect()
        } else {
            let more = self.left_out(&all, &genres);
            all.into_iter().chain(more).collect::<Vec<_>>()
        };
        Ok(rows.into_iter().filter_map(|r| {
            let (id, cmd) = (r.id?, r.cmd?);
            Some(Channel {
                category_remote_id: r.genre, name: r.name.unwrap_or_else(|| id.clone()), logo: self.logo(r.logo), number: r.number.and_then(|n| int(&n)),
                tvg_id: r.xmltv_id, stream_url: self.link("itv", &cmd, None), remote_id: id, ..Default::default()
            })
        }).collect())
    }

    fn incomplete(&self, kind: Kind) -> bool { kind != Kind::Movie && self.missed[(kind == Kind::Series) as usize].load(Relaxed) }

    fn vod_categories(&self) -> Result<Vec<Category>> { self.vod_cats(&mut self.vod.lock().unwrap()) }

    fn movies(&self, arrived: &mut dyn FnMut(&[Movie])) -> Result<Vec<Movie>> { Ok(self.vod(arrived)?.movies.clone()) }

    /// The app never asks for this: a portal has no film details.
    fn movie_detail(&self, _id: &str) -> Result<MovieDetail> { Err(Error::data("Stalker movies have no detail call")) }

    fn series_categories(&self) -> Result<Vec<Category>> {
        let mut own = self.own_series_categories()?;
        if let Some(v) = self.vod_for_series(&own)? { own.extend(v.series_categories.iter().cloned()); }
        Ok(own)
    }

    fn series(&self, arrived: &mut dyn FnMut(&[Series])) -> Result<Vec<Series>> {
        let cats = self.own_series_categories()?;
        let mut own = self.optional(cats.iter().map(|c| {
            let rows = self.client.paged(&[("type", "series"), ("category", &c.remote_id)], &mut |page| {
                arrived(&page.iter().filter_map(|r| self.series_row(c, r)).collect::<Vec<_>>())
            })?;
            Ok(rows.iter().filter_map(|r| self.series_row(c, r)).collect::<Vec<_>>())
        }).collect::<Result<Vec<_>>>().map(|v| v.concat()))?;
        if let Some(v) = self.vod_for_series(&cats)? { own.extend(v.series.iter().cloned()); }
        Ok(own)
    }

    fn series_detail(&self, id: &str) -> Result<SeriesDetail> {
        let module = if id.starts_with("vod:") { "vod" } else { "series" };
        let movie_id = id.strip_prefix("vod:").unwrap_or(id);
        let ask = |season: &str| self.client.paged(&[("type", module), ("movie_id", movie_id), ("season_id", season), ("episode_id", "0")], &mut |_| {});
        let seasons = ask("0")?;
        let digits = regex("[0-9]+");
        let mut episodes = Vec::new();
        for (i, s) in seasons.iter().enumerate() {
            let season = int_field(s, "season_number")
                .or_else(|| int(digits.find(&field(s, "name")?)?.as_str()))
                .unwrap_or(i as i64 + 1);
            let numbers: Vec<i64> = s.get("series").and_then(Value::as_array).into_iter().flatten()
                .filter_map(|v| match v { Value::String(s) => int(s), Value::Number(n) => int(&n.to_string()), _ => None }).collect();
            let season_id = field(s, "id");
            let episode = |remote_id, number, title, stream_url| Episode { remote_id, season, number, title, stream_url, ..Default::default() };
            match field(s, "cmd") {
                // Old style: the season's cmd plus series=<episode>.
                Some(cmd) if !numbers.is_empty() => episodes.extend(numbers.iter().map(|&n| {
                    episode(format!("{}:{n}", season_id.as_deref().unwrap_or("null")), n, format!("Episode {n}"), self.link("vod", &cmd, Some(n)))
                })),
                _ => {
                    let Some(season_id) = season_id else { continue };
                    episodes.extend(ask(&season_id)?.iter().enumerate().filter_map(|(j, e)| {
                        let cmd = field(e, "cmd")?;
                        let n = int_field(e, "series_number").unwrap_or(j as i64 + 1);
                        Some(Episode {
                            plot: field(e, "description"), thumb: self.logo(field(e, "screenshot_uri")),
                            ..episode(field(e, "id").unwrap_or_else(|| format!("{season_id}:{n}")), n, field(e, "name").unwrap_or_else(|| format!("Episode {n}")), self.link("vod", &cmd, None))
                        })
                    }));
                }
            }
        }
        let mut seen = HashSet::new();
        episodes.retain(|e| seen.insert(e.remote_id.clone()));
        episodes.sort_by_key(|e| (e.season, e.number));
        let first = seasons.first();
        let of = |name| first.and_then(|s| field(s, name));
        Ok(SeriesDetail {
            series: Series { remote_id: id.into(), name: of("name").unwrap_or_else(|| id.into()), ..Default::default() },
            backdrop: None, plot: of("description"), genre: of("genres_str"), episodes,
        })
    }

    /// A portal has no guide address; users add one in the guide settings.
    fn epg_urls(&self) -> Vec<String> { vec![] }
}

/// What a saved playlist says about its portal.
pub struct PortalAccount { pub url: String, pub username: Option<String>, pub password: Option<String>, pub user_agent: Option<String> }

/// Resolves saved `stalker://` links at play time, keeping one portal session per playlist.
pub struct StalkerLinks { http: Arc<Http>, clients: Mutex<HashMap<i64, (String, Arc<StalkerClient>)>> }

impl StalkerLinks {
    pub fn new(http: Arc<Http>) -> Self { Self { http, clients: Default::default() } }

    /// The session for this playlist; an edited playlist gets a new one.
    pub fn client(&self, id: i64, a: &PortalAccount) -> Arc<StalkerClient> {
        let key = [Some(&a.url), a.username.as_ref(), a.password.as_ref(), a.user_agent.as_ref()].map(|s| s.map_or("null", |s| s)).join("\0");
        let mut clients = self.clients.lock().unwrap();
        if let Some((_, c)) = clients.get(&id).filter(|(k, _)| *k == key) { return c.clone(); }
        let c = Arc::new(StalkerClient::new(&a.url, StalkerLogin::from(a.username.as_deref(), a.password.as_deref()), self.http.clone(), a.user_agent.as_deref()));
        clients.insert(id, (key, c.clone()));
        c
    }

    /// The real stream address for a saved link; other links come back unchanged.
    pub fn resolve(&self, stream_url: &str, account: impl FnOnce(i64) -> Option<PortalAccount>) -> Result<String> {
        let Some(link) = StalkerLink::parse(stream_url) else { return Ok(stream_url.into()) };
        let a = account(link.provider_id).ok_or_else(removed)?;
        self.client(link.provider_id, &a).resolve(stream_url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::testing::{Answer, Server};
    use std::collections::HashMap;

    const LOAD: &str = "/stalker_portal/server/load.php";

    #[derive(Default)]
    struct State {
        tokens: u32,
        expire_once: bool,
        drop_once: bool,
        /// Answer this many requests after the login with 429 first.
        busy: u32,
        /// The series module answers with this.
        series: u16,
        profile: String,
        all_channels: String,
        genres: String,
        /// (path, query, whole request head)
        requests: Vec<(String, HashMap<String, String>, String)>,
    }
    struct Portal { server: Server, state: Arc<Mutex<State>> }
    impl Portal {
        fn set(&self) -> std::sync::MutexGuard<'_, State> { self.state.lock().unwrap() }
        fn asked(&self, key: &str, value: &str) -> usize { self.set().requests.iter().filter(|r| r.1.get(key).is_some_and(|v| v == value)).count() }
        fn url(&self, p: &str) -> String { format!("{}{p}", self.server.base) }
        fn client_at(&self, p: &str) -> Arc<StalkerClient> { Arc::new(StalkerClient::new(&self.url(p), login(), Arc::new(Http::new()), None)) }
        fn client(&self) -> Arc<StalkerClient> { self.client_at("/c/") }
        fn source(&self) -> StalkerSource { StalkerSource::new(7, self.client(), false) }
    }

    fn login() -> StalkerLogin { StalkerLogin { mac: "00:1A:79:AA:BB:CC".into(), serial: Some("SN1".into()), device_id: Some("DEV".into()), ..Default::default() } }

    fn portal() -> Portal {
        let state = Arc::new(Mutex::new(State {
            profile: r#"{"js":{"id":"77","name":"box","status":0}}"#.into(),
            all_channels: r#"{"js":{"data":[
                {"id":"1","name":"BBC One","number":"101","cmd":"ffmpeg http://localhost/ch/1_","logo":"/stalker_portal/misc/logos/1.png","tv_genre_id":"10","xmltv_id":"bbc1.uk"},
                {"id":"2","name":"No cmd"}]}}"#.into(),
            genres: r#"{"js":[{"id":"*","title":"All"},{"id":"10","title":"UK News"}]}"#.into(),
            ..Default::default()
        }));
        let s = state.clone();
        Portal { server: Server::new(move |p, all| answer(&mut s.lock().unwrap(), p, all)), state }
    }

    fn answer(s: &mut State, p: &str, all: &str) -> Answer {
        let (path, q) = p.split_once('?').unwrap_or((p, ""));
        let q: HashMap<String, String> = url::form_urlencoded::parse(q.as_bytes()).into_owned().collect();
        s.requests.push((path.into(), q.clone(), all.into()));
        let get = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
        let with = |status, k: &str, v: &str| Answer { headers: vec![(k.into(), v.into())], ..Answer::status(status) };
        if path.starts_with("/fwd") { return with(302, "Location", "/stalker_portal/c/"); }
        match path {
            "/stalker_portal/c/" => return "<html><title>stalker_portal</title></html>".into(),
            "/server/load.php" => return "<html>not here</html>".into(),
            LOAD => {}
            _ => return Answer::status(404),
        }
        let action = get("action");
        if s.series > 0 && get("type") == "series" { return Answer::status(s.series); }
        if action == "handshake" { s.tokens += 1; return format!(r#"{{"js":{{"token":"T{}"}}}}"#, s.tokens).into(); }
        if !all.contains(&format!("authorization: Bearer T{}\r\n", s.tokens)) { return Answer::status(401); }
        if s.busy > 0 && action != "get_profile" { s.busy -= 1; return with(429, "Retry-After", "1"); }
        if s.drop_once && action == "get_ordered_list" { s.drop_once = false; return with(200, "Content-Length", "1000"); }
        if s.expire_once && action != "get_profile" { s.expire_once = false; return "Authorization failed.".into(); }
        match (get("type"), action) {
            ("stb", "get_profile") => s.profile.clone(),
            ("itv", "get_genres") => s.genres.clone(),
            ("itv", "get_all_channels") => s.all_channels.clone(),
            ("itv", "get_ordered_list") => r#"{"js":{"total_items":1,"max_page_items":14,"data":[{"id":"9","name":"Paged","cmd":"ffrt http://localhost/ch/9_"}]}}"#.into(),
            ("vod", "get_categories") => r#"{"js":[{"id":"*","title":"All"},{"id":"5","title":"Films"}]}"#.into(),
            ("vod", "get_ordered_list") => if get("movie_id") == "300" {
                r#"{"js":{"total_items":2,"max_page_items":14,"data":[
                    {"id":"300:1","name":"Season 1","cmd":"eyJ0eXBlIjoic2VyaWVzIn0=","series":[1,2,3]},
                    {"id":"300:2","name":"Season 2","cmd":"eyJzIjoyfQ==","series":[1]}]}}"#.into()
            } else {
                match get("p") {
                    "1" => r#"{"js":{"total_items":3,"max_page_items":2,"data":[
                        {"id":"100","name":"Film A","cmd":"/media/100.mpg","year":"2019-01-01","rating_imdb":"7.1","screenshot_uri":"http://img/a.jpg"},
                        {"id":"300","name":"Old Show","is_series":"1","cmd":"x"}]}}"#.into(),
                    "2" => r#"{"js":{"total_items":3,"max_page_items":2,"data":[{"id":"101","name":"Film B","cmd":"/media/101.mpg"}]}}"#.into(),
                    _ => r#"{"js":{"data":[]}}"#.into(),
                }
            },
            ("vod", "create_link") => {
                let cmd = get("cmd");
                if cmd == "broken" || cmd.starts_with("http://direct") { r#"{"js":{"cmd":""}}"#.into() }
                else { format!(r#"{{"js":{{"cmd":"ffmpeg http://cdn/vod/{}?s={}&play_token=abc"}}}}"#, cmd.rsplit('/').next().unwrap(), get("series")) }
            }
            ("itv", "create_link") => r#"{"js":{"cmd":"ffmpeg http://cdn/live/1.ts?play_token=xyz"}}"#.into(),
            ("series", "get_categories") => r#"{"js":[{"id":"20","title":"Drama"}]}"#.into(),
            ("series", "get_ordered_list") => if get("season_id") == "s1" {
                r#"{"js":{"total_items":2,"max_page_items":14,"data":[
                    {"id":"e1","name":"Pilot","series_number":"1","cmd":"/media/e1.mkv"},{"id":"e2","name":"Two","series_number":"2","cmd":"/media/e2.mkv"}]}}"#.into()
            } else if get("movie_id") == "400" {
                r#"{"js":{"total_items":1,"max_page_items":14,"data":[{"id":"s1","name":"Season 3","season_number":"3"}]}}"#.into()
            } else {
                r#"{"js":{"total_items":1,"max_page_items":14,"data":[{"id":"400","name":"New Show","year":"2021"}]}}"#.into()
            },
            _ => r#"{"js":[]}"#.into(),
        }.into()
    }

    fn names(c: &[Channel]) -> Vec<&str> { c.iter().map(|c| c.name.as_str()).collect() }
    fn titles(m: &[Movie]) -> Vec<&str> { m.iter().map(|m| m.name.as_str()).collect() }
    fn link(module: &str, cmd: &str, series: Option<i64>) -> StalkerLink { StalkerLink { provider_id: 7, module: module.into(), cmd: cmd.into(), series } }

    #[test] fn finds_endpoint_and_sends_box_identity() {
        let p = portal();
        let cats = p.source().live_categories().unwrap();
        assert_eq!(cats.iter().map(|c| (c.remote_id.as_str(), c.name.as_str())).collect::<Vec<_>>(), [("10", "UK News")]);
        let s = p.set();
        assert_eq!(s.requests.iter().map(|r| (r.0.as_str(), r.1["action"].as_str())).collect::<Vec<_>>(),
            [("/portal.php", "handshake"), ("/server/load.php", "handshake"), (LOAD, "handshake"), (LOAD, "get_profile"), (LOAD, "get_genres")]);
        let (_, q, head) = &s.requests[3];
        assert_eq!((q["sn"].as_str(), q["device_id"].as_str(), q["device_id2"].as_str(), q["stb_type"].as_str()), ("SN1", "DEV", "DEV", "MAG250"));
        assert!(head.contains("cookie: mac=00%3A1A%3A79%3AAA%3ABB%3ACC; stb_lang=en; timezone="));
        assert!(head.contains("MAG200") && head.contains("x-user-agent: Model: MAG250; Link: WiFi"));
        assert!(head.contains(&format!("referer: {}/c/", p.server.base)) && !head.contains("accept: */*"));
        assert!(head.starts_with(&format!("GET {LOAD}?type=stb&action=get_profile&hd=1&ver=ImageDescription%3A%200.2.18")));
        assert!(head.contains("&not_valid_token=0&JsHttpRequest=1-xml HTTP"));
    }

    #[test] fn channels_keep_cmd_in_link_not_a_token() {
        let p = portal();
        let chs = p.source().live_channels().unwrap();
        assert_eq!(chs.len(), 1);
        let c = &chs[0];
        assert_eq!((c.name.as_str(), c.number, c.category_remote_id.as_deref(), c.tvg_id.as_deref()), ("BBC One", Some(101), Some("10"), Some("bbc1.uk")));
        assert_eq!(c.logo.as_deref(), Some(p.url("/stalker_portal/misc/logos/1.png").as_str()));
        assert_eq!(c.stream_url, "stalker://7/itv?cmd=ffmpeg+http%3A%2F%2Flocalhost%2Fch%2F1_");
        assert_eq!(StalkerLink::parse(&c.stream_url), Some(link("itv", "ffmpeg http://localhost/ch/1_", None)));
    }

    #[test] fn channels_fall_back_to_paged_genres() {
        // An empty list, and a list of another shape.
        for all in [r#"{"js":{"data":[]}}"#, r#"{"js":[{"id":"1","name":"Array, not data"}]}"#, r#"{"js":false}"#] {
            let p = portal();
            p.set().all_channels = all.into();
            assert_eq!(names(&p.source().live_channels().unwrap()), ["Paged"]);
        }
    }

    #[test] fn channels_numbers_and_extra_fields_are_read() {
        let p = portal();
        p.set().all_channels = r#"{"js":{"total_items":1,"data":[{"id":5,"name":"Num","number":7,"cmd":"ffrt http://localhost/ch/5_","tv_genre_id":10,"logo":"","censored":1,"epg":[]}]}}"#.into();
        let chs = p.source().live_channels().unwrap();
        assert_eq!(chs.len(), 1);
        assert_eq!((chs[0].remote_id.as_str(), chs[0].number, chs[0].category_remote_id.as_deref(), &chs[0].logo), ("5", Some(7), Some("10"), &None));
    }

    #[test] fn channels_left_out_of_the_full_list_are_asked_per_genre() {
        let p = portal();
        p.set().genres = r#"{"js":[{"id":"10","title":"UK News"},{"id":"66","title":"For Adults"}]}"#.into();
        let chs = p.source().live_channels().unwrap();
        assert_eq!(names(&chs), ["BBC One", "Paged"]);
        assert_eq!(chs[1].category_remote_id.as_deref(), Some("66"));
        assert_eq!((p.asked("action", "get_ordered_list"), p.asked("genre", "66")), (1, 1));
    }

    #[test] fn too_many_requests_waits_and_asks_again() {
        let p = portal();
        p.set().busy = 2;
        assert_eq!(p.source().live_categories().unwrap().len(), 1);
        assert_eq!(p.asked("action", "get_genres"), 3);
    }

    #[test] fn rate_limit_wait_uses_retry_after_or_backs_off() {
        assert_eq!((rate_limit_wait(Some("5"), 0), rate_limit_wait(Some("999"), 0)), (5000, 60_000));
        assert_eq!((rate_limit_wait(None, 0), rate_limit_wait(Some("soon"), 2), rate_limit_wait(None, 9)), (2000, 8000, 32_000));
    }

    #[test] fn channels_handshake_again_when_the_token_runs_out() {
        let p = portal();
        let s = p.source();
        s.live_categories().unwrap();
        p.set().expire_once = true;
        assert_eq!(names(&s.live_channels().unwrap()), ["BBC One"]);
        assert_eq!(p.set().tokens, 2);
    }

    #[test] fn vod_pages_and_splits_old_style_series() {
        let p = portal();
        let s = p.source();
        let mut early = vec![];
        let movies = s.movies(&mut |m| early.extend_from_slice(m)).unwrap();
        assert_eq!(titles(&movies), ["Film A", "Film B"]);
        assert_eq!(early, movies);
        let a = &movies[0];
        assert_eq!((a.year, a.rating, a.category_remote_id.as_deref()), (Some(2019), Some(7.1), Some("5")));
        let series = s.series(&mut |_| {}).unwrap();
        let mut got: Vec<_> = series.iter().map(|s| (s.remote_id.as_str(), s.name.as_str())).collect();
        got.sort();
        assert_eq!(got, [("400", "New Show"), ("vod:300", "Old Show")]);
        let cats: Vec<_> = s.series_categories().unwrap().into_iter().map(|c| c.remote_id).collect();
        assert_eq!(cats, ["20", "vod:5"]);
    }

    #[test] fn old_style_seasons_list_episode_numbers() {
        let d = portal().source().series_detail("vod:300").unwrap();
        assert_eq!(d.episodes.iter().map(|e| (e.season, e.number)).collect::<Vec<_>>(), [(1, 1), (1, 2), (1, 3), (2, 1)]);
        assert_eq!(d.episodes[1].remote_id, "300:1:2");
        assert_eq!(d.episodes[1].stream_url, "stalker://7/vod?cmd=eyJ0eXBlIjoic2VyaWVzIn0%3D&series=2");
    }

    #[test] fn new_style_seasons_list_episode_rows() {
        let d = portal().source().series_detail("400").unwrap();
        assert_eq!(d.episodes.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["Pilot", "Two"]);
        assert_eq!(d.episodes[0].season, 3);
        assert_eq!(StalkerLink::parse(&d.episodes[0].stream_url), Some(link("vod", "/media/e1.mkv", None)));
    }

    #[test] fn create_link_strips_prefix_and_falls_back() {
        let p = portal();
        let c = p.client();
        assert_eq!(c.create_link(&link("itv", "ffmpeg http://localhost/ch/1_", None)).unwrap(), "http://cdn/live/1.ts?play_token=xyz");
        assert_eq!(c.create_link(&link("vod", "x", Some(2))).unwrap(), "http://cdn/vod/x?s=2&play_token=abc");
        assert_eq!(c.create_link(&link("vod", "http://direct/stream.ts", None)).unwrap(), "http://direct/stream.ts");
        assert_eq!(c.create_link(&link("vod", "broken", None)).unwrap_err().to_string(), "The portal didn't give a stream link for this item");
    }

    #[test] fn expired_token_handshakes_once_again() {
        let p = portal();
        let c = p.client();
        c.call(&[("type", "itv"), ("action", "get_genres")]).unwrap();
        p.set().expire_once = true;
        assert!(c.call(&[("type", "itv"), ("action", "get_genres")]).unwrap().to_string().contains("UK News"));
        assert_eq!(p.set().tokens, 2);
    }

    #[test] fn blocked_mac_is_explained() {
        let p = portal();
        p.set().profile = r#"{"js":{"id":null,"block_msg":"Your STB is blocked"}}"#.into();
        assert_eq!(p.source().live_categories().unwrap_err().to_string(), "Portal: Your STB is blocked");
        p.set().profile = "{\"js\":false}".into();
        assert_eq!(p.source().live_categories().unwrap_err().to_string(), "The portal didn't accept this MAC address");
    }

    #[test] fn refused_without_a_serial_says_what_else_it_may_need() {
        let p = portal();
        p.set().profile = r#"{"js":{"id":null,"block_msg":"Please contact your provider<br>to register this device.(SN1001)"}}"#.into();
        let said = "Portal: Please contact your provider to register this device.(SN1001)";
        assert_eq!(p.source().live_categories().unwrap_err().to_string(), said);
        let bare = StalkerClient::new(&p.url("/c/"), StalkerLogin { serial: None, ..login() }, Arc::new(Http::new()), None);
        let e = StalkerSource::new(7, Arc::new(bare), false).live_categories().unwrap_err().to_string();
        assert!(e.starts_with(said) && e.contains("serial number and device ID"));
    }

    #[test] fn a_forwarding_address_leads_to_the_portal() {
        let p = portal();
        let c = p.client_at("/fwd");
        let cats = StalkerSource::new(7, c.clone(), false).live_categories().unwrap();
        assert_eq!(cats[0].name, "UK News");
        assert_eq!(c.base(), p.server.base);
    }

    #[test] fn a_redirect_keeps_the_token_only_on_the_same_server() {
        let other = Server::new(|_, head| head.contains("authorization").to_string().into());
        let to = other.base.clone();
        let first = Server::new(move |p, head| match p {
            "/a" => Answer { headers: vec![("Location".into(), "/b".into())], ..Answer::status(302) },
            "/b" => head.contains("authorization").to_string().into(),
            _ => Answer { headers: vec![("Location".into(), to.clone())], ..Answer::status(302) },
        });
        let follow = |p: &str| get(&Http::new(), &format!("{}{p}", first.base), &[("Authorization", "Bearer x")], "a").unwrap().1.text(10).unwrap();
        assert_eq!((follow("/a").as_str(), follow("/away").as_str()), ("true", "false"));
    }

    #[test] fn movies_off_does_not_read_the_film_pages_for_series() {
        let p = portal();
        let s = StalkerSource::new(7, p.client(), true);
        assert_eq!(s.series(&mut |_| {}).unwrap().into_iter().map(|s| s.remote_id).collect::<Vec<_>>(), ["400"]);
        assert_eq!(s.series_categories().unwrap().into_iter().map(|c| c.remote_id).collect::<Vec<_>>(), ["20"]);
        assert_eq!(p.asked("type", "vod"), 0);
    }

    #[test] fn pages_still_come_in_full_after_too_many_requests() {
        let p = portal();
        let s = p.source();
        s.live_categories().unwrap();
        p.set().busy = 3;
        assert_eq!(titles(&s.movies(&mut |_| {}).unwrap()), ["Film A", "Film B"]);
    }

    #[test] fn a_dropped_page_is_asked_again() {
        let p = portal();
        let s = p.source();
        s.live_categories().unwrap();
        p.set().drop_once = true;
        assert_eq!(titles(&s.movies(&mut |_| {}).unwrap()), ["Film A", "Film B"]);
        assert_eq!(p.asked("p", "1"), 2);
    }

    #[test] fn a_film_without_cmd_plays_by_its_id() {
        assert_eq!(vod_cmd(&serde_json::json!({"id":12,"name":"F"})).as_deref(), Some("/media/12.mpg"));
        assert_eq!(vod_cmd(&serde_json::json!({"id":12,"cmd":"abc"})).as_deref(), Some("abc"));
    }

    #[test] fn no_portal_is_explained() {
        let p = portal();
        let e = StalkerSource::new(7, p.client_at("/nothing/"), false).live_categories().unwrap_err().to_string();
        assert_eq!(e, format!("No Stalker portal found at {}/nothing", p.server.base));
        let bad = StalkerClient::new("http://user1:S3cretPw@127.0.0.1:1/c/", login(), Arc::new(Http::new()), None);
        let e = bad.call(&[]).unwrap_err().to_string();
        assert!(e.starts_with("Couldn't reach the portal: ") && !e.contains("S3cretPw") && !e.contains("00:1A"), "{e}");
    }

    #[test] fn resolver_adds_agent_and_rejects_gone_playlist() {
        let p = portal();
        let links = StalkerLinks::new(Arc::new(Http::new()));
        let url = p.url("/stalker_portal/c/");
        let account = |id| (id == 7).then(|| PortalAccount { url: url.clone(), username: Some("00:1a:79:aa:bb:cc".into()), password: Some("SN1\nDEV".into()), user_agent: Some("My Box".into()) });
        let saved = link("itv", "ffmpeg http://localhost/ch/1_", None).to_string();
        for _ in 0..2 { assert_eq!(links.resolve(&saved, account).unwrap(), "http://cdn/live/1.ts?play_token=xyz|User-Agent=My%20Box"); }
        assert_eq!(p.set().tokens, 1);
        assert_eq!(links.resolve("http://plain/a.ts", account).unwrap(), "http://plain/a.ts");
        assert_eq!(links.resolve("stalker://8/itv?cmd=x", account).unwrap_err().to_string(), "This playlist was removed");
        assert_eq!(p.source().resolve("http://plain/a.ts").unwrap(), "http://plain/a.ts");
    }

    #[test] fn a_link_without_its_stream_number_gets_the_channels() {
        let cmd = "ffmpeg http://p/play/live.php?mac=00:1A&stream=25211&extension=ts";
        assert_eq!(with_stream_id("http://p/play/live.php?mac=00:1A&stream=&play_token=x", cmd), "http://p/play/live.php?mac=00:1A&stream=25211&play_token=x");
        assert_eq!(with_stream_id("http://p/a?stream=7&t=x", cmd), "http://p/a?stream=7&t=x");
        assert_eq!(with_stream_id("http://p/a?stream=", "ffmpeg http://p/1"), "http://p/a?stream=");
    }

    #[test] fn helpers() {
        for u in ["http://p.example.com/c/", "http://p.example.com/stalker_portal/c/", "http://p.example.com/stalker_portal/server/load.php"] {
            assert_eq!(portal_base(u), "http://p.example.com");
        }
        assert_eq!(portal_base("http://p.example.com:8080/portal.php"), "http://p.example.com:8080");
        assert!(is_valid_mac("00:1a:79:aa:bb:cc") && !is_valid_mac("00:1A:79:AA:BB") && !is_valid_mac("00-1A-79-AA-BB-CC"));
        assert_eq!(cmd_url("ffmpeg http://x/1.ts").as_deref(), Some("http://x/1.ts"));
        assert_eq!(cmd_url("http://x/1.ts").as_deref(), Some("http://x/1.ts"));
        assert_eq!(cmd_url("/media/1.mpg"), None);
        let l = StalkerLink { provider_id: 3, module: "vod".into(), cmd: "a b&c=d/é".into(), series: Some(4) };
        assert_eq!(l.to_string(), "stalker://3/vod?cmd=a+b%26c%3Dd%2F%C3%A9&series=4");
        assert_eq!(StalkerLink::parse(&l.to_string()), Some(l));
        assert_eq!(added_ms("2024-05-01 18:30:00"), Some(1_714_588_200_000));
        assert_eq!(added_ms("0000-00-00 00:00:00"), None);
    }

    #[test] fn stalker_login_packing_is_backward_compatible() {
        let l = |serial: Option<&str>, d: Option<&str>, d2: Option<&str>, m: Option<&str>| StalkerLogin { mac: "M".into(), serial: serial.map(Into::into), device_id: d.map(Into::into), device_id2: d2.map(Into::into), model: m.map(Into::into) };
        let from = |p: &str| StalkerLogin::from(Some(" m "), Some(p));
        assert_eq!(from("SN"), l(Some("SN"), None, None, None));
        assert_eq!(from("SN\nDEV"), l(Some("SN"), Some("DEV"), None, None));
        assert_eq!(from("SN\nDEV\nDEV2\nMAG322"), l(Some("SN"), Some("DEV"), Some("DEV2"), Some("MAG322")));
        assert_eq!(from("\n\n\nMAG322"), l(None, None, None, Some("MAG322")));
        let x = l(Some("SN"), None, Some("D2"), Some("MAG322"));
        assert_eq!(x.packed().as_deref(), Some("SN\n\nD2\nMAG322"));
        assert_eq!(from(&x.packed().unwrap()), x);
        assert_eq!(l(Some("SN"), Some("DEV"), Some(" "), Some("")).packed().as_deref(), Some("SN\nDEV"));
        assert_eq!(l(Some(" "), None, None, None).packed(), None);
        assert_eq!(from(&l(None, Some("DEV"), None, None).packed().unwrap()), l(None, Some("DEV"), None, None));
    }
    #[test] fn a_passing_error_is_not_a_portal_without_series() {
        let p = portal();
        p.set().series = 502;
        let s = p.source();
        assert!(s.series_categories().is_ok() && s.series(&mut |_| {}).is_ok());
        assert!(s.incomplete(Kind::Series) && !s.incomplete(Kind::Live));
        p.set().series = 404;
        let s = p.source();
        s.series(&mut |_| {}).unwrap();
        assert!(!s.incomplete(Kind::Series));
    }
}
