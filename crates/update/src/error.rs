use std::path::Path;

pub type Result<T> = std::result::Result<T, UpdateError>;

/// Nothing is installed when any of these is returned.
#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("the update was cancelled")]
    Cancelled,
    /// GitHub couldn't be reached or answered with an error. Worth trying again later.
    #[error("{0}")]
    Network(String),
    /// A signature, size or hash didn't match.
    #[error("{0}")]
    Untrusted(String),
    /// Signed or local data this version can't use.
    #[error("{0}")]
    Invalid(String),
    #[error("{context}: {source}")]
    Io {
        context: String,
        source: std::io::Error,
    },
}

pub(crate) fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(UpdateError::Invalid(message.into()))
}

pub(crate) fn untrusted<T>(message: impl Into<String>) -> Result<T> {
    Err(UpdateError::Untrusted(message.into()))
}

pub(crate) trait IoContext<T> {
    fn at(self, action: &str, path: &Path) -> Result<T>;
}

impl<T> IoContext<T> for std::io::Result<T> {
    fn at(self, action: &str, path: &Path) -> Result<T> {
        self.map_err(|source| UpdateError::Io {
            context: format!("Couldn't {action} {}", path.display()),
            source,
        })
    }
}
