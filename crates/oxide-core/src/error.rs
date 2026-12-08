use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum OxideError {
    #[error("session not found: {0}")]
    SessionNotFound(Uuid),

    #[error("approval gate not found or already resolved: {0}")]
    GateNotFound(Uuid),

    #[error("checkpoint not found: {0}")]
    CheckpointNotFound(String),

    #[error("invalid input: {0}")]
    InvalidInput(String),

    #[error("driver error ({driver}): {message}")]
    Driver { driver: String, message: String },

    #[error("voice provider error: {0}")]
    Voice(String),

    #[error("storage error: {0}")]
    Storage(#[from] rusqlite::Error),

    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("operation cancelled")]
    Cancelled,
}

pub type OxideResult<T> = Result<T, OxideError>;
