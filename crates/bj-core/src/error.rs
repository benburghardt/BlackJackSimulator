use thiserror::Error;

/// Errors produced by the bj-core engine.
#[derive(Debug, Error)]
pub enum BjError {
    #[error("invalid rules: {0}")]
    InvalidRules(String),

    #[error("shoe is empty")]
    ShoeEmpty,

    #[error("illegal action: {0}")]
    IllegalAction(String),

    #[error("invalid state: {0}")]
    InvalidState(String),
}
