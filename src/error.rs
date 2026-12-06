use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("PTP/IP protocol error: {0}")]
    PtpIp(String),

    #[error("PTP response 0x{code:04x}: {message}")]
    PtpResponse { code: u16, message: String },

    #[error("CCAPI error: {0}")]
    Ccapi(String),

    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("identity error: {0}")]
    Identity(String),

    #[error("discovery error: {0}")]
    Discovery(String),

    #[error("unsupported property or value: {0}")]
    Unsupported(String),

    #[error("not connected")]
    NotConnected,

    #[error("{0}")]
    Other(String),
}
