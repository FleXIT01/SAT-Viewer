use std::fmt;
use std::io;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Protocol(String),
    Unsupported(String),
    NotFound(String),
    InvalidConfig(String),
    Timeout(String),
    Tuner(String),
    Cam(String),
    Json(serde_json::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(err) => write!(f, "E/A-Fehler: {err}"),
            Error::Protocol(msg) => write!(f, "Protokollfehler: {msg}"),
            Error::Unsupported(msg) => write!(f, "Nicht unterstützt: {msg}"),
            Error::NotFound(msg) => write!(f, "Nicht gefunden: {msg}"),
            Error::InvalidConfig(msg) => write!(f, "Ungültige Konfiguration: {msg}"),
            Error::Timeout(msg) => write!(f, "Zeitüberschreitung: {msg}"),
            Error::Tuner(msg) => write!(f, "Tuner-Fehler: {msg}"),
            Error::Cam(msg) => write!(f, "CAM-Fehler: {msg}"),
            Error::Json(err) => write!(f, "JSON-Fehler: {err}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(err) => Some(err),
            Error::Json(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        Error::Io(err)
    }
}

impl From<serde_json::Error> for Error {
    fn from(err: serde_json::Error) -> Self {
        Error::Json(err)
    }
}
