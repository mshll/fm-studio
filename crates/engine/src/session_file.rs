use crate::{LoadError, Session};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum SessionError {
    Io(io::Error),
    Parse(String),
    Source { path: PathBuf, error: LoadError },
    RateMismatch { path: PathBuf, rate: u32, session: u32 },
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SessionError::Io(e) => write!(f, "could not read or write the session: {e}"),
            SessionError::Parse(e) => write!(f, "the session file is damaged: {e}"),
            SessionError::Source { path, error } => write!(f, "{}: {error}", path.display()),
            SessionError::RateMismatch { path, rate, session } => {
                write!(f, "{} is {rate} Hz and the session is {session} Hz", path.display())
            }
        }
    }
}

impl std::error::Error for SessionError {}

pub fn save_session(_session: &Session, _path: &Path) -> Result<(), SessionError> {
    todo!()
}

pub fn load_session(_path: &Path) -> Result<Session, SessionError> {
    todo!()
}
