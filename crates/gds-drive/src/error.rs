use std::fmt;

/// Sign-in and token errors. Messages never include tokens, codes or secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    /// No refresh token is stored.
    NotSignedIn,
    /// The user cancelled or Google refused (`error=` on the callback).
    Denied(String),
    /// Google returned no refresh token.
    NoRefreshToken,
    /// The refresh token was revoked or expired: sign in again.
    InvalidGrant,
    /// Sign-in was not finished in time.
    Timeout,
    /// HTTP or protocol problem.
    Http(String),
    /// Local I/O problem (listener, files).
    Io(String),
    /// Token storage problem.
    Store(String),
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSignedIn => write!(f, "Not signed in to Google."),
            Self::Denied(code) => write!(f, "Google sign-in was cancelled or refused ({code})."),
            Self::NoRefreshToken => write!(
                f,
                "Google did not return a refresh token. Remove GD Sync's access in your Google account settings and sign in again."
            ),
            Self::InvalidGrant => write!(f, "Your Google sign-in expired or was revoked. Please sign in again."),
            Self::Timeout => write!(f, "Sign-in was not completed in time. Please try again."),
            Self::Http(m) => write!(f, "Google sign-in request failed: {m}"),
            Self::Io(m) => write!(f, "Sign-in error: {m}"),
            Self::Store(m) => write!(f, "Could not store the Google sign-in: {m}"),
        }
    }
}

impl std::error::Error for AuthError {}
