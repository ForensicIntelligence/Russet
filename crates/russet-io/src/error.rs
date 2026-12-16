//! Unified error types for `russet-io`.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum IoError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("invalid format: {0}")]
    InvalidFormat(String),

    #[error("unsupported feature or format: {0}")]
    Unsupported(String),

    #[error("corrupt or truncated data: {0}")]
    CorruptData(String),

    #[error("invalid ICC color profile: {0}")]
    IccInvalid(String),

    #[error("serialization error: {0}")]
    Serialization(String),
}

pub type IoResult<T> = Result<T, IoError>;
