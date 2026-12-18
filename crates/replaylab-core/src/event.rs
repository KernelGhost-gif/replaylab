use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{ReplayError, Result};

/// Current on-disk event format version.
pub const FORMAT_VERSION: u16 = 1;

/// One deterministic input, observation, state transition, or checkpoint marker.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Event {
    /// On-disk schema version.
    pub version: u16,
    /// Zero-based, contiguous event number.
    pub sequence: u64,
    /// Caller-supplied monotonic logical time; units are defined by the producer.
    pub logical_time: u64,
    /// Application-defined event category.
    pub kind: String,
    /// Earlier event sequence numbers that causally precede this event.
    pub parents: Vec<u64>,
    /// JSON payload captured by the producer.
    pub payload: Value,
    /// Hash of the preceding event, or null for the first event.
    pub previous_hash: Option<String>,
    /// BLAKE3 digest of this event's hash material.
    pub hash: String,
}

#[derive(Serialize)]
struct HashMaterial<'a> {
    version: u16,
    sequence: u64,
    logical_time: u64,
    kind: &'a str,
    parents: &'a [u64],
    payload: &'a Value,
    previous_hash: Option<&'a str>,
}

#[derive(Serialize)]
struct SemanticMaterial<'a> {
    version: u16,
    sequence: u64,
    logical_time: u64,
    kind: &'a str,
    parents: &'a [u64],
    payload: &'a Value,
}

impl Event {
    pub(crate) fn validate_shape(&self) -> Result<()> {
        if self.version != FORMAT_VERSION {
            return Err(ReplayError::UnsupportedVersion {
                actual: self.version,
                expected: FORMAT_VERSION,
            });
        }

        if self.kind.trim().is_empty() {
            return Err(ReplayError::InvalidEventKind {
                sequence: self.sequence,
                reason: "kind must not be empty",
            });
        }
        if self.kind.len() > 128 {
            return Err(ReplayError::InvalidEventKind {
                sequence: self.sequence,
                reason: "kind must be at most 128 UTF-8 bytes",
            });
        }
        if self.kind.chars().any(char::is_control) {
            return Err(ReplayError::InvalidEventKind {
                sequence: self.sequence,
                reason: "kind must not contain control characters",
            });
        }

        if self.parents.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(ReplayError::InvalidParents {
                sequence: self.sequence,
                reason: "parent sequence numbers must be strictly increasing",
            });
        }
        if self.parents.iter().any(|parent| *parent >= self.sequence) {
            return Err(ReplayError::InvalidParents {
                sequence: self.sequence,
                reason: "every parent must refer to an earlier event",
            });
        }

        Ok(())
    }

    pub(crate) fn calculate_hash(&self) -> Result<String> {
        let material = HashMaterial {
            version: self.version,
            sequence: self.sequence,
            logical_time: self.logical_time,
            kind: &self.kind,
            parents: &self.parents,
            payload: &self.payload,
            previous_hash: self.previous_hash.as_deref(),
        };

        let encoded = serde_json::to_vec(&material).map_err(ReplayError::Serialization)?;
        Ok(blake3::hash(&encoded).to_hex().to_string())
    }

    /// Computes a stable digest of semantic event content.
    ///
    /// Unlike the chain hash, this digest excludes previous_hash. It is suitable
    /// for comparing event meaning across independently diverged histories.
    pub fn semantic_hash(&self) -> Result<String> {
        let material = SemanticMaterial {
            version: self.version,
            sequence: self.sequence,
            logical_time: self.logical_time,
            kind: &self.kind,
            parents: &self.parents,
            payload: &self.payload,
        };
        let encoded = serde_json::to_vec(&material).map_err(ReplayError::Serialization)?;
        Ok(blake3::hash(&encoded).to_hex().to_string())
    }
}
