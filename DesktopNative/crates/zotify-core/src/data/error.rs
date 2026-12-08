//! Every failure the user can see, with the words we show them.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppError {
    TailscaleOff,
    Offline,
    Unreachable,
    Timeout,
    WrongLogin,
    NotAServer,
    CleartextBlocked,
    SignedOut,
    ReservedName,
    Server(String),
    Unknown(String),
}

impl AppError {
    pub fn title(&self) -> &str {
        match self {
            AppError::TailscaleOff => "Tailscale is off",
            AppError::Offline => "You're offline",
            AppError::Unreachable => "Can't reach server",
            AppError::Timeout => "Server is taking too long",
            AppError::WrongLogin => "Wrong username or password",
            AppError::NotAServer => "No music server there",
            AppError::CleartextBlocked => "Address not allowed",
            AppError::SignedOut => "Signed out",
            AppError::ReservedName => "Name not available",
            AppError::Server(_) => "Server error",
            AppError::Unknown(_) => "Something went wrong",
        }
    }

    pub fn message(&self) -> &str {
        match self {
            AppError::TailscaleOff => "Turn on Tailscale to reach your server.",
            AppError::Offline => "Connect to Wi-Fi, then try again.",
            AppError::Unreachable => "Is Tailscale on? If it is, the server may be down.",
            AppError::Timeout => "It may still be waking up. Try again in a moment.",
            AppError::WrongLogin => "Check your login and try again.",
            AppError::NotAServer => "Check the server address.",
            AppError::CleartextBlocked => "This server needs https://. Plain http:// works only for the server the app was built for.",
            AppError::SignedOut => "Sign in to keep listening.",
            AppError::ReservedName => "“Downloads” is kept for your downloaded songs.",
            AppError::Server(detail) | AppError::Unknown(detail) => detail,
        }
    }

    /// One line for small spaces like the login form or a snackbar.
    pub fn summary(&self) -> &str {
        match self {
            AppError::TailscaleOff | AppError::Unreachable => "Can't reach server — is Tailscale on?",
            AppError::ReservedName => self.message(),
            _ => self.title(),
        }
    }

    /// Errors that mean the server can't be reached from here right now (as opposed to a
    /// problem with one song).
    pub fn is_no_connection(&self) -> bool {
        matches!(self, AppError::TailscaleOff | AppError::Offline | AppError::Unreachable | AppError::Timeout)
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.title())
    }
}

impl std::error::Error for AppError {}

pub fn subsonic_error(code: i32, message: Option<&str>) -> AppError {
    match code {
        40 => AppError::WrongLogin,
        41 => AppError::Server("This server doesn't support token login.".into()),
        50 => AppError::Server("This account isn't allowed to do that.".into()),
        70 => AppError::Server("Not found on the server.".into()),
        _ => AppError::Server(message.map(str::to_string).unwrap_or_else(|| format!("Error {code}"))),
    }
}

/// Maps an HTTP failure to what we tell the user (the Kotlin `Throwable.toAppError()`).
pub fn from_http(error: &ureq::Error) -> AppError {
    use std::io::ErrorKind;
    match error {
        ureq::Error::Timeout(_) => AppError::Timeout,
        ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => AppError::Unreachable,
        ureq::Error::StatusCode(404) => AppError::NotAServer,
        ureq::Error::StatusCode(code) => AppError::Server(format!("HTTP {code}")),
        ureq::Error::Io(io) => match io.kind() {
            ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted => AppError::Timeout,
            ErrorKind::ConnectionRefused
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::NotConnected
            | ErrorKind::BrokenPipe
            | ErrorKind::UnexpectedEof
            | ErrorKind::AddrNotAvailable
            | ErrorKind::HostUnreachable
            | ErrorKind::NetworkUnreachable
            | ErrorKind::NetworkDown => AppError::Unreachable,
            _ => AppError::Unknown(io.to_string()),
        },
        ureq::Error::Protocol(_) => AppError::NotAServer,
        other => AppError::Unknown(other.to_string()),
    }
}
