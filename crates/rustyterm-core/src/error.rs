use thiserror::Error;

/// Errors produced by domain validation or identifier handling.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CoreError {
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("invalid identifier: {0}")]
    InvalidId(String),
}

pub type CoreResult<T> = Result<T, CoreError>;
