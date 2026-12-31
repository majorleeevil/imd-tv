//! Web requests. Playlist servers may have a self-signed certificate; anything else is checked (`strict`).
use crate::{Error, Result};
use std::{collections::HashSet, io::Read, net::{IpAddr, ToSocketAddrs}, sync::Mutex, time::Duration};
use ureq::{Agent, Body, tls::TlsConfig};

pub struct Http { strict: Agent, lenient: Agent, untrusted: Mutex<HashSet<String>>, pretend: Option<String> }

/// How to ask. The default is a plain GET to a playlist server.
#[derive(Clone, Default)]
pub struct Req<'a> {
    pub user_agent: Option<&'a str>,
    pub headers: &'a [(&'a str, &'a str)],
    /// The whole request, body included. Without it, a minute's silence ends it, however long it all takes.
    pub timeout: Option<Duration>,
    /// Refuse a certificate the system doesn't trust.
    pub strict: bool,
    /// Sent as a POST, with its content type.
    pub post: Option<(&'a str, &'a [u8])>,
    /// Hand back a redirect instead of following it.
    pub no_redirects: bool,
    /// Silence that ends a long answer, in place of a minute.
    pub silence: Option<Duration>,
    /// Ask for it to be deleted.
    pub delete: bool,
}

pub struct Response { inner: ureq::http::Response<Body> }
impl Response {
    pub fn status(&self) -> u16 { self.inner.status().as_u16() }
    /// Where it came from in the end, after any redirects.
    pub fn url(&self) -> String { ureq::ResponseExt::get_uri(&self.inner).to_string() }
    pub fn header(&self, name: &str) -> Option<&str> { self.inner.headers().get(name)?.to_str().ok() }
    pub fn reader(self) -> impl Read + Send + 'static { self.inner.into_body().into_reader() }
    /// The whole answer; more than `limit` bytes is an error.
    pub fn bytes(self, limit: u64) -> Result<Vec<u8>> {
        let mut v = Vec::new();
        self.reader().take(limit + 1).read_to_end(&mut v)?;
        if v.len() as u64 > limit { return Err(Error::data("The answer was far bigger than expected")); }
        Ok(v)
    }
    pub fn text(self, limit: u64) -> Result<String> { Ok(String::from_utf8_lossy(&self.bytes(limit)?).into_owned()) }
}

fn agent(strict: bool) -> Agent {
    Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .timeout_per_read(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        // 1.5 sends none unless asked to.
        .accept(ureq::config::AutoHeaderValue::None)
        .tls_config(TlsConfig::builder().disable_verification(!strict).build())
        .build().into()
}

impl Default for Http { fn default() -> Self { Self::new() } }
impl Http {
    pub fn new() -> Self { Self { strict: agent(true), lenient: agent(false), untrusted: Default::default(), pretend: None } }
    /// For tests: every address outside this computer is asked of the server at `base` instead, as /web/its host/its path.
    pub fn pretending(base: &str) -> Self { Self { pretend: Some(base.into()), ..Self::new() } }
    /// Connections of their own, which [`close`](Self::close) ends all at once.
    pub fn own(&self) -> Self { Self { strict: agent(true), lenient: agent(false), untrusted: Mutex::new(self.untrusted.lock().unwrap().clone()), pretend: self.pretend.clone() } }
    /// Ends every connection now, one in the middle of an answer too. Nothing can be asked afterwards.
    pub fn close(&self) { self.strict.clone().shutdown(); self.lenient.clone().shutdown(); }

    /// The answer, whatever its status.
    pub fn send(&self, url: &str, r: &Req) -> Result<Response> {
        // Spaces and accents in an address are common in playlists.
        let mut u = url::Url::parse(url.trim()).map_err(|_| Error::data("That isn't a web address"))?;
        if let Some(to) = &self.pretend && u.host_str() != Some("127.0.0.1") { u = url::Url::parse(&format!("{to}/web/{}{}", u.host_str().unwrap_or(""), &u[url::Position::BeforePath..])).map_err(|_| Error::data("That isn't a web address"))?; }
        if !matches!(u.scheme(), "http" | "https") { return Err(Error::data("That isn't a web address")); }
        let host = u.host_str().unwrap_or_default().to_string();
        let known = self.untrusted.lock().unwrap().contains(&host);
        let first = self.once(if known && !r.strict { &self.lenient } else { &self.strict }, &u, r);
        let done = match first {
            Err(ureq::Error::Rustls(_) | ureq::Error::Tls(_) | ureq::Error::Io(_)) if u.scheme() == "https" && !r.strict && !known => {
                let again = self.once(&self.lenient, &u, r);
                if again.is_ok() { self.untrusted.lock().unwrap().insert(host.clone()); }
                again
            }
            x => x,
        };
        done.map(|inner| Response { inner }).map_err(|e| explain(e, &u))
    }
    /// The answer, if the server said it was fine.
    pub fn get(&self, url: &str, r: &Req) -> Result<Response> {
        let a = self.send(url, r)?;
        if (200..300).contains(&a.status()) { Ok(a) } else { Err(Error::Http(a.status())) }
    }
    /// Whether this server's certificate was refused and then accepted anyway, for a warning when a playlist is added.
    pub fn untrusted(&self, url: &str) -> bool { url::Url::parse(url).ok().and_then(|u| Some(self.untrusted.lock().unwrap().contains(u.host_str()?))).unwrap_or(false) }

    fn once(&self, a: &Agent, u: &url::Url, r: &Req) -> std::result::Result<ureq::http::Response<Body>, ureq::Error> {
        let agent = r.user_agent.unwrap_or("IMD TV");
        match r.post {
            Some((kind, body)) => {
                let mut q = a.post(u.as_str()).header("User-Agent", agent).header("Content-Type", kind);
                for (k, v) in r.headers { q = q.header(*k, *v); }
                let q = q.config().timeout_global(r.timeout);
                if r.no_redirects { q.max_redirects(0) } else { q }.build().send(body)
            }
            None => {
                let mut q = if r.delete { a.delete(u.as_str()) } else { a.get(u.as_str()) }.header("User-Agent", agent);
                for (k, v) in r.headers { q = q.header(*k, *v); }
                let q = q.config().timeout_global(r.timeout);
                let q = if let Some(s) = r.silence { q.timeout_per_read(Some(s)).timeout_recv_response(Some(s)) } else { q };
                if r.no_redirects { q.max_redirects(0) } else { q }.build().call()
            }
        }
    }
}

/// In plain words, without the address.
fn explain(e: ureq::Error, u: &url::Url) -> Error {
    let host = u.host_str().unwrap_or_default();
    // An ad blocker's DNS answers 0.0.0.0.
    let blocked = || (host, u.port_or_known_default().unwrap_or(80)).to_socket_addrs().is_ok_and(|mut l| l.all(|a| match a.ip() { IpAddr::V4(i) => i.is_unspecified(), IpAddr::V6(i) => i.is_unspecified() }));
    Error::net(match e {
        ureq::Error::HostNotFound => format!("{host} can't be found. Check the address and your internet connection"),
        ureq::Error::Timeout(_) => format!("{host} didn't answer in time"),
        ureq::Error::Rustls(_) | ureq::Error::Tls(_) => format!("{host} has a security certificate that can't be trusted"),
        ureq::Error::TooManyRedirects => format!("{host} kept sending the app elsewhere"),
        _ if blocked() => format!("{host} is blocked on your network, probably by an ad blocker"),
        ureq::Error::ConnectionFailed | ureq::Error::Io(_) => format!("Couldn't connect to {host}"),
        _ => format!("{host} sent an answer the app couldn't read"),
    })
}

/// A web server for tests: answers each request with what `f` gives for its first line and headers.
#[doc(hidden)]
pub mod testing {
    use std::{io::{BufRead, BufReader, Read, Write}, net::TcpListener, sync::{Arc, Mutex}};
    pub struct Server { pub base: String, pub seen: Arc<Mutex<Vec<String>>>, pub bodies: Arc<Mutex<Vec<Vec<u8>>>> }
    pub struct Answer { pub status: u16, pub kind: String, pub body: Vec<u8>, pub headers: Vec<(String, String)> }
    impl<T: Into<Vec<u8>>> From<T> for Answer { fn from(b: T) -> Self { Answer { status: 200, kind: "application/json".into(), body: b.into(), headers: vec![] } } }
    impl Answer { pub fn status(status: u16) -> Self { Answer { status, ..Self::from("") } } }
    impl Server {
        /// `f` gets the path with its query, and the whole request (head, blank line, body). `seen` lists the paths in order.
        pub fn new(f: impl Fn(&str, &str) -> Answer + Send + Sync + 'static) -> Self {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}", l.local_addr().unwrap());
            let seen = Arc::new(Mutex::new(vec![]));
            let bodies = Arc::new(Mutex::new(vec![]));
            let (f, log, sent) = (Arc::new(f), seen.clone(), bodies.clone());
            std::thread::spawn(move || for s in l.incoming() {
                let (Ok(mut s), f, log, sent) = (s, f.clone(), log.clone(), sent.clone()) else { return };
                std::thread::spawn(move || {
                    let mut r = BufReader::new(s.try_clone().unwrap());
                    let (mut head, mut len) = (String::new(), 0);
                    loop {
                        let mut line = String::new();
                        if r.read_line(&mut line).unwrap_or(0) == 0 { return; }
                        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") { len = n.trim().parse().unwrap_or(0); }
                        head += &line;
                        if line == "\r\n" { break; }
                    }
                    let mut body = vec![0; len];
                    let _ = r.read_exact(&mut body);
                    let path = head.split(' ').nth(1).unwrap_or("/").to_string();
                    log.lock().unwrap().push(path.clone());
                    sent.lock().unwrap().push(body.clone());
                    let a = f(&path, &(head + &String::from_utf8_lossy(&body)));
                    let extra: String = a.headers.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
                    let _ = write!(s, "HTTP/1.1 {} X\r\nContent-Type: {}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n", a.status, a.kind, a.body.len());
                    let _ = s.write_all(&a.body);
                });
            });
            Server { base, seen, bodies }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{testing::*, *};

    #[test] fn asks_and_reads() {
        let s = Server::new(|p, all| format!("{p} {} {}", all.contains("agent: Box") || all.contains("Agent: Box"), all.contains("hello")).into());
        let h = Http::new();
        let r = Req { user_agent: Some("Box"), post: Some(("text/plain", b"hello")), ..Default::default() };
        assert_eq!(h.get(&format!("{}/a b?x=1", s.base), &r).unwrap().text(100).unwrap(), "/a%20b?x=1 true true");
    }
    #[test] fn errors_are_plain_and_hold_no_address() {
        let s = Server::new(|_, _| Answer::status(403));
        let h = Http::new();
        let e = h.get(&format!("{}/user1/S3cretPw", s.base), &Default::default()).err().unwrap();
        assert_eq!(e, Error::Http(403));
        for u in ["http://127.0.0.1:1/user1/S3cretPw", "nonsense/S3cretPw", "file:///S3cretPw", "http://nowhere.invalid/S3cretPw"] {
            assert!(!h.get(u, &Default::default()).err().unwrap().to_string().contains("S3cretPw"));
        }
    }
    #[test] fn an_answer_too_big_is_refused() {
        let s = Server::new(|_, _| "0123456789".into());
        assert!(Http::new().get(&s.base, &Default::default()).unwrap().text(9).is_err());
    }
    #[test] fn a_whole_request_can_be_limited() {
        let s = Server::new(|_, _| { std::thread::sleep(Duration::from_secs(3)); "".into() });
        let r = Req { timeout: Some(Duration::from_millis(200)), ..Default::default() };
        assert!(Http::new().get(&s.base, &r).err().unwrap().to_string().contains("in time"));
    }
}
