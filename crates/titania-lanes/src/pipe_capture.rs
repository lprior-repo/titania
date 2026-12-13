use std::io::{self, Read};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum PipeDrainError {
    #[error("pipe read failed: {0}")]
    Io(#[source] io::Error),
    #[error("pipe output exceeded byte cap of {limit}")]
    LimitExceeded { limit: usize },
    #[error("pipe output was not valid UTF-8")]
    InvalidUtf8,
}

pub fn read_bounded_bytes<R: Read>(pipe: R, limit: usize) -> Result<Vec<u8>, PipeDrainError> {
    let read_limit = u64::try_from(limit.saturating_add(1))
        .map_err(|_size_err| PipeDrainError::LimitExceeded { limit })?;
    let mut limited = pipe.take(read_limit);
    let mut buf = Vec::new();
    let _ = limited.read_to_end(&mut buf).map_err(PipeDrainError::Io)?;
    if buf.len() > limit { Err(PipeDrainError::LimitExceeded { limit }) } else { Ok(buf) }
}

pub fn read_bounded_utf8<R: Read>(pipe: R, limit: usize) -> Result<String, PipeDrainError> {
    let bytes = read_bounded_bytes(pipe, limit)?;
    String::from_utf8(bytes).map_err(|_utf8| PipeDrainError::InvalidUtf8)
}
