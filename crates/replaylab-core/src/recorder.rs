use std::io::Write;

use serde_json::Value;

use crate::{Checkpoint, Event, FORMAT_VERSION, ReplayError, Result};

/// Appends versioned events to a newline-delimited JSON writer.
///
/// A recorder becomes unusable after a failed write because the underlying
/// stream may contain a partial final record.
pub struct Recorder<W> {
    writer: W,
    next_sequence: Option<u64>,
    last_logical_time: Option<u64>,
    previous_hash: Option<String>,
    poisoned: bool,
}

impl<W: Write> Recorder<W> {
    /// Creates a recorder at sequence zero.
    pub fn new(writer: W) -> Self {
        Self {
            writer,
            next_sequence: Some(0),
            last_logical_time: None,
            previous_hash: None,
            poisoned: false,
        }
    }

    /// Continues recording from a verified checkpoint, creating a branch suffix.
    pub fn from_checkpoint(writer: W, checkpoint: &Checkpoint) -> Result<Self> {
        checkpoint.verify()?;
        let next_sequence = checkpoint
            .sequence()
            .checked_add(1)
            .ok_or(ReplayError::SequenceExhausted)?;

        Ok(Self {
            writer,
            next_sequence: Some(next_sequence),
            last_logical_time: Some(checkpoint.logical_time()),
            previous_hash: Some(checkpoint.event_hash().to_owned()),
            poisoned: false,
        })
    }

    /// Validates and appends one event, returning the exact event written.
    ///
    /// Parent sequence numbers must be strictly increasing and refer only to
    /// events already recorded. Logical time may remain equal but must not regress.
    pub fn record(
        &mut self,
        logical_time: u64,
        kind: impl Into<String>,
        parents: Vec<u64>,
        payload: Value,
    ) -> Result<Event> {
        if self.poisoned {
            return Err(ReplayError::RecorderPoisoned);
        }

        let sequence = self.next_sequence.ok_or(ReplayError::SequenceExhausted)?;

        if let Some(previous) = self.last_logical_time {
            if logical_time < previous {
                return Err(ReplayError::LogicalTimeRegression {
                    sequence,
                    previous,
                    actual: logical_time,
                });
            }
        }

        let mut event = Event {
            version: FORMAT_VERSION,
            sequence,
            logical_time,
            kind: kind.into(),
            parents,
            payload,
            previous_hash: self.previous_hash.clone(),
            hash: String::new(),
        };
        event.validate_shape()?;
        event.hash = event.calculate_hash()?;

        let mut encoded = serde_json::to_vec(&event).map_err(ReplayError::Serialization)?;
        encoded.push(b'\n');

        if let Err(source) = self.writer.write_all(&encoded) {
            self.poisoned = true;
            return Err(ReplayError::Io(source));
        }

        self.next_sequence = sequence.checked_add(1);
        self.last_logical_time = Some(logical_time);
        self.previous_hash = Some(event.hash.clone());

        Ok(event)
    }

    /// Flushes pending bytes to the underlying writer.
    pub fn flush(&mut self) -> Result<()> {
        if self.poisoned {
            return Err(ReplayError::RecorderPoisoned);
        }

        if let Err(source) = self.writer.flush() {
            self.poisoned = true;
            return Err(ReplayError::Io(source));
        }

        Ok(())
    }

    /// Flushes the stream and returns the underlying writer.
    pub fn finish(mut self) -> Result<W> {
        self.flush()?;
        Ok(self.writer)
    }
}
