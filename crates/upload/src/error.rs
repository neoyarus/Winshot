use std::io;

pub type Result<T> = std::result::Result<T, Error>;

/// Everything that can go wrong. Messages are ready to show and never contain keys, tokens or request URLs.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("Upload cancelled")]
    Cancelled,
    #[error("Google Drive not signed in")]
    NotSignedIn,
    /// Google no longer accepts the saved sign-in. The user has to sign in again.
    #[error("Authentication expired")]
    SignInExpired,
    #[error("Google sign-in was declined")]
    SignInDeclined,
    #[error("Google sign-in timed out")]
    SignInTimedOut,
    /// The user signed out or in again while the operation was running.
    #[error("Account changed during upload")]
    AccountChanged,
    #[error("S3 not configured. Check Settings.")]
    S3NotConfigured,
    #[error("Invalid S3 endpoint URL")]
    InvalidS3Endpoint,
    /// The file, its name or its MIME type cannot be uploaded.
    #[error("{0}")]
    InvalidFile(String),
    #[error("{message} (HTTP {status})")]
    Http { status: u16, message: String },
    #[error("S3 error ({status}): {message}")]
    S3 { status: u16, message: String },
    /// The server answered successfully, but not with what was expected.
    #[error("{0}")]
    UnexpectedResponse(&'static str),
    #[error("Network error: {0}")]
    Network(String),
    #[error("Could not access saved credentials: {0}")]
    Credentials(#[source] io::Error),
    #[error("Could not read the file to upload: {0}")]
    File(#[source] io::Error),
    #[error("{0}")]
    System(#[source] io::Error),
}
