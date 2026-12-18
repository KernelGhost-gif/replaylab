use std::io::{Read, Write};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{Event, ReplayError, Result};

/// Current on-disk checkpoint format version.
pub const CHECKPOINT_FORMAT_VERSION: u16 = 1;

/// A durable snapshot of application state immediately after one event.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    version: u16,
    sequence: u64,
    logical_time: u64,
    event_hash: String,
    state: Value,
    hash: String,
}

#[derive(Serialize)]
struct CheckpointHashMaterial<'a> {
    version: u16,
    sequence: u64,
    logical_time: u64,
    event_hash: &'a str,
    state: &'a Value,
}

impl Checkpoint {
    pub(crate) fn capture<S: Serialize>(event: &Event, state: &S) -> Result<Self> {
        let state = serde_json::to_value(state).map_err(ReplayError::Serialization)?;
        let mut checkpoint = Self {
            version: CHECKPOINT_FORMAT_VERSION,
            sequence: event.sequence,
            logical_time: event.logical_time,
            event_hash: event.hash.clone(),
            state,
            hash: String::new(),
        };
        checkpoint.hash = checkpoint.calculate_hash()?;
        checkpoint.verify()?;
        Ok(checkpoint)
    }

    /// Parses one complete JSON checkpoint document and verifies its digest.
    pub fn from_reader<R: Read>(mut reader: R) -> Result<Self> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes)?;
        let checkpoint: Self =
            serde_json::from_slice(&bytes).map_err(ReplayError::Serialization)?;
        checkpoint.verify()?;
        Ok(checkpoint)
    }

    /// Writes the checkpoint as one JSON document followed by a newline.
    pub fn write_to<W: Write>(&self, mut writer: W) -> Result<()> {
        self.verify()?;
        serde_json::to_writer(&mut writer, self).map_err(ReplayError::Serialization)?;
        writer.write_all(b"\n")?;
        writer.flush()?;
        Ok(())
    }

    /// Verifies the checkpoint schema, event anchor shape, and state digest.
    pub fn verify(&self) -> Result<()> {
        if self.version != CHECKPOINT_FORMAT_VERSION {
            return Err(ReplayError::UnsupportedCheckpointVersion {
                actual: self.version,
                expected: CHECKPOINT_FORMAT_VERSION,
            });
        }
        if !is_lower_hex_digest(&self.event_hash) {
            return Err(ReplayError::InvalidCheckpoint {
                reason: "event hash must be 64 lowercase hexadecimal characters",
            });
        }
        if !is_lower_hex_digest(&self.hash) {
            return Err(ReplayError::InvalidCheckpoint {
                reason: "checkpoint hash must be 64 lowercase hexadecimal characters",
            });
        }
        if self.calculate_hash()? != self.hash {
            return Err(ReplayError::CheckpointHashMismatch);
        }
        Ok(())
    }

    fn calculate_hash(&self) -> Result<String> {
        let material = CheckpointHashMaterial {
            version: self.version,
            sequence: self.sequence,
            logical_time: self.logical_time,
            event_hash: &self.event_hash,
            state: &self.state,
        };
        let encoded =
            serde_json::to_vec(&material).map_err(ReplayError::Serialization)?;
        Ok(blake3::hash(&encoded).to_hex().to_string())
    }

    /// Returns the sequence number whose resulting state is stored.
    pub fn sequence(&self) -> u64 {
        self.sequence
    }

    /// Returns the logical time of the checkpoint event.
    pub fn logical_time(&self) -> u64 {
        self.logical_time
    }

    /// Returns the hash of the event that anchors this checkpoint.
    pub fn event_hash(&self) -> &str {
        &self.event_hash
    }

    /// Decodes the saved application state into the caller's state type.
    pub fn state<S: DeserializeOwned>(&self) -> Result<S> {
        serde_json::from_value(self.state.clone()).map_err(ReplayError::InvalidCheckpointState)
    }
}

fn is_lower_hex_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}
