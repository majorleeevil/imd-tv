use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;

/// What went wrong, in words for the person using the app. Never holds an address: those can carry a login.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// The server answered with this HTTP status.
    Http(u16),
    Net(String),
    /// The answer, a file or an address isn't what it should be.
    Data(String),
    Db(String),
    Cancelled,
}

impl Error {
    pub fn data(s: impl Into<String>) -> Self { Self::Data(s.into()) }
    pub fn net(s: impl Into<String>) -> Self { Self::Net(s.into()) }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Http(401 | 403) => write!(f, "The server refused the login"),
            Self::Http(c) => write!(f, "The server answered with error {c}"),
            Self::Net(s) | Self::Data(s) => f.write_str(s),
            Self::Db(s) => write!(f, "The app's database had a problem: {s}"),
            Self::Cancelled => write!(f, "Stopped"),
        }
    }
}
impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error { fn from(e: rusqlite::Error) -> Self { Self::Db(e.to_string()) } }
impl From<serde_json::Error> for Error {
    // Its own text can quote the answer it couldn't read.
    fn from(e: serde_json::Error) -> Self { Self::Data(format!("The answer couldn't be read (line {}, column {})", e.line(), e.column())) }
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Net(match e.kind() {
            std::io::ErrorKind::TimedOut => "The server stopped answering".into(),
            std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset => "The connection was lost".into(),
            k => k.to_string(),
        })
    }
}
