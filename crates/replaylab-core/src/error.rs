use std::io;

/// Errors returned while recording, validating, or replaying an event log.
#[derive(Debug, thiserror::Error)]
pub enum ReplayError {
    #[error("I/O error while handling replay log: {0}")]
    Io(#[from] io::Error),

    #[error("JSON serialization failed: {0}")]
    Serialization(#[source] serde_json::Error),

    #[error("invalid JSON on line {line}: {source}")]
    InvalidJson {
        line: usize,
        #[source]
        source: serde_json::Error,
    },

    #[error("blank record on line {line}; empty lines are not permitted")]
    EmptyLine { line: usize },

    #[error("unsupported event format version {actual}; expected {expected}")]
    UnsupportedVersion { actual: u16, expected: u16 },

    #[error("expected event sequence {expected}, found {actual}")]
    SequenceMismatch { expected: u64, actual: u64 },

    #[error(
        "logical time regressed at event {sequence}: previous={previous}, actual={actual}"
    )]
    LogicalTimeRegression {
        sequence: u64,
        previous: u64,
        actual: u64,
    },

    #[error("event {sequence} has an invalid kind: {reason}")]
    InvalidEventKind {
        sequence: u64,
        reason: &'static str,
    },

    #[error("event {sequence} has invalid causal parents: {reason}")]
    InvalidParents {
        sequence: u64,
        reason: &'static str,
    },

    #[error("previous-event hash does not match at event {sequence}")]
    PreviousHashMismatch { sequence: u64 },

    #[error("event hash verification failed at event {sequence}")]
    HashMismatch { sequence: u64 },

    #[error("event sequence space is exhausted")]
    SequenceExhausted,

    #[error("recorder is poisoned after a failed write and cannot continue")]
    RecorderPoisoned,

    #[error("event application failed at sequence {sequence}: {message}")]
    ApplyFailed { sequence: u64, message: String },
}

/// Result type used by the ReplayLab core.
pub type Result<T> = std::result::Result<T, ReplayError>;
