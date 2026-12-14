#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("storage error: {0}")]
    Storage(String),
    #[error("packet capture failed: {0}")]
    Capture(String),
    #[error("tray icon failed: {0}")]
    Tray(String),
    #[error("system error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
