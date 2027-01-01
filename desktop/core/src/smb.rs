//! Folders on another computer or a NAS (SMB 2 and 3): what is in them, and reading a file from any place.
use crate::{Error, Result};
use smb2::{ClientConfig, SmbClient, Tree};
use std::{sync::{Mutex, OnceLock}, time::{Duration, UNIX_EPOCH}};

/// Where, and as whom. An empty user is a guest.
#[derive(Clone, PartialEq)]
pub struct Share { pub server: String, pub share: String, pub folder: String, pub user: String, pub password: String }

/// (server, share, folder inside it) from "\\nas\Media\Films", "nas/Media", "smb://nas/Media/Films/"; none without a share.
pub fn parse_address(typed: &str) -> Option<(String, String, String)> {
    let t = typed.trim();
    let t = t.strip_prefix("smb:").unwrap_or(t).replace('\\', "/");
    let parts: Vec<&str> = t.split('/').filter(|p| !p.trim().is_empty()).collect();
    (parts.len() >= 2).then(|| (parts[0].to_string(), parts[1].to_string(), parts[2..].join("/")))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry { pub name: String, pub folder: bool, /// Epoch ms.
    pub written: i64 }

fn wrong(e: smb2::Error) -> Error {
    use smb2::ErrorKind::*;
    log::info!("network share: {:?}", e.kind());
    match e.kind() {
        AuthRequired | AccessDenied | SigningRequired | GuestSessionRefused => Error::Http(401),
        NotFound => Error::data("That is no longer on the share"),
        _ => Error::net("Couldn't reach the network share"),
    }
}

/// The library only waits inside a runtime: one, shared.
fn wait<T>(f: impl Future<Output = smb2::Result<T>>) -> Result<T> {
    static RUN: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUN.get_or_init(|| tokio::runtime::Builder::new_multi_thread().worker_threads(1).thread_name("network share").enable_all().build().expect("a runtime")).block_on(f).map_err(wrong)
}

/// Signed in to a share.
pub struct Connected { client: Mutex<SmbClient>, tree: Tree }

impl Share {
    pub fn connect(&self) -> Result<Connected> {
        // "host:port" for a share on another port than 445; an IPv6 address has more than one ':' and gets brackets.
        let addr = match self.server.matches(':').count() { 0 => format!("{}:445", self.server), 1 => self.server.clone(), _ => format!("[{}]:445", self.server.trim_matches(['[', ']'])) };
        // "DOMAIN\user" logins are common on Windows shares.
        let (domain, user) = self.user.trim().split_once('\\').unwrap_or(("", self.user.trim()));
        let sign_in = |user: &str| wait(SmbClient::connect(ClientConfig { addr: addr.clone(), timeout: Duration::from_secs(15), username: user.into(), password: self.password.clone(), domain: domain.into(), auto_reconnect: true, ..Default::default() }));
        // Servers differ in which of the two guests they take.
        let mut client = if user.is_empty() { sign_in("Guest").or_else(|_| sign_in(""))? } else { sign_in(user)? };
        let tree = wait(client.connect_share(&self.share)).map_err(|e| if e == Error::data("That is no longer on the share") { Error::data("The server has no share of that name") } else { e })?;
        Ok(Connected { client: Mutex::new(client), tree })
    }
    /// `path` inside the folder this share is opened at.
    pub fn inside(&self, path: &str) -> String { [self.folder.trim_matches('/'), path].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/") }
}

impl Connected {
    /// What is directly in a folder ("" = the share's top).
    pub fn list(&self, folder: &str) -> Result<Vec<Entry>> {
        let mut c = self.client.lock().unwrap_or_else(|e| e.into_inner());
        let l = wait(c.list_directory(&mut self.tree.clone(), folder))?;
        Ok(l.into_iter().filter(|e| e.name != "." && e.name != ".." && !e.is_link()).map(|e| Entry { name: e.name, folder: e.is_directory, written: e.modified.to_system_time().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |t| t.as_millis() as i64) }).collect())
    }
}

/// A file on a share, read in big pieces: a request for every few KB starves a player.
pub struct ShareFile { file: smb2::FileReader, pub size: u64, held: Mutex<(u64, Vec<u8>)>, _client: SmbClient }
const PIECE: u64 = 1 << 20;
impl ShareFile {
    pub fn open(s: &Share, path: &str) -> Result<Self> {
        let c = s.connect()?;
        let mut client = c.client.into_inner().unwrap_or_else(|e| e.into_inner());
        let file = wait(client.open_file_reader(&c.tree, path))?;
        Ok(Self { size: file.size(), file, held: Default::default(), _client: client })
    }
    /// 0 at the end.
    pub fn read_at(&self, b: &mut [u8], at: u64) -> Result<usize> {
        if b.is_empty() || at >= self.size { return Ok(0); }
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        if at < held.0 || at >= held.0 + held.1.len() as u64 {
            *held = (at, wait(self.file.read_at(at, PIECE.min(self.size - at)))?);
            if held.1.is_empty() { return Ok(0); }
        }
        let from = (at - held.0) as usize;
        let n = b.len().min(held.1.len() - from);
        b[..n].copy_from_slice(&held.1[from..from + n]);
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn addresses_in_every_shape() {
        let a = |t: &str| parse_address(t).map(|(a, b, c)| format!("{a}|{b}|{c}"));
        assert_eq!([r"172.16.0.253\claude", r"\\nas\Media\Films\HD\", "smb://nas/Media/Films/", "nas/Media", "nas", ""].map(|t| a(t).unwrap_or_default()), ["172.16.0.253|claude|", "nas|Media|Films/HD", "nas|Media|Films", "nas|Media|", "", ""]);
    }
    /// Against a real server: SMB_TEST="server:port/share user password a/file/in/it".
    #[test] #[ignore] fn a_share_is_listed_and_read() {
        let e = std::env::var("SMB_TEST").unwrap();
        let p: Vec<&str> = e.split(' ').collect();
        let (server, share, folder) = parse_address(p[0]).unwrap();
        let s = Share { server, share, folder, user: p[1].into(), password: p[2].into() };
        println!("{:?}", s.connect().unwrap().list("").unwrap());
        let f = ShareFile::open(&s, p[3]).unwrap();
        let (mut all, mut b) = (vec![], [0; 70_000]);
        loop { let n = f.read_at(&mut b, all.len() as u64).unwrap(); if n == 0 { break; } all.extend_from_slice(&b[..n]); }
        assert_eq!(all.len() as u64, f.size);
        assert_eq!(f.read_at(&mut b[..10], 5).unwrap(), 10);
        assert_eq!(b[..10], all[5..15]);
        assert_eq!(Share { password: "wrong".into(), ..s.clone() }.connect().err(), Some(Error::Http(401)));
        assert_eq!(Share { share: "nothere".into(), ..s.clone() }.connect().err(), Some(Error::data("The server has no share of that name")));
        assert_eq!(ShareFile::open(&s, "no/such.mkv").err(), Some(Error::data("That is no longer on the share")));
        assert!(!Share { share: "Open".into(), user: "".into(), password: "".into(), ..s }.connect().unwrap().list("").unwrap().is_empty(), "a guest");
    }
}
