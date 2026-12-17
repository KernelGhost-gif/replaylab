use std::fmt::Display;
use std::io::{BufRead, Write};

use crate::{Event, ReplayError, Result};

/// A fully validated event log.
///
/// Events cannot be mutated through this type after validation. Construct a new
/// log with ReplayLog::from_events to validate a modified event collection.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplayLog {
    events: Vec<Event>,
}

impl ReplayLog {
    /// Parses and validates a newline-delimited JSON event stream.
    pub fn from_reader<R: BufRead>(mut reader: R) -> Result<Self> {
        let mut events = Vec::new();
        let mut line = String::new();
        let mut line_number = 0_usize;

        loop {
            line.clear();
            let bytes_read = reader.read_line(&mut line)?;
            if bytes_read == 0 {
                break;
            }

            line_number += 1;
            if line.trim().is_empty() {
                return Err(ReplayError::EmptyLine { line: line_number });
            }

            let event = serde_json::from_str::<Event>(line.trim()).map_err(|source| {
                ReplayError::InvalidJson {
                    line: line_number,
                    source,
                }
            })?;
            events.push(event);
        }

        Self::from_events(events)
    }

    /// Validates an in-memory event collection before making it replayable.
    pub fn from_events(events: Vec<Event>) -> Result<Self> {
        Self::verify(&events)?;
        Ok(Self { events })
    }

    /// Checks sequence, time, causal references, hash links, and event hashes.
    pub fn verify(events: &[Event]) -> Result<()> {
        let mut previous_logical_time = None;
        let mut previous_hash: Option<&str> = None;

        for (index, event) in events.iter().enumerate() {
            let expected_sequence = index as u64;
            if event.sequence != expected_sequence {
                return Err(ReplayError::SequenceMismatch {
                    expected: expected_sequence,
                    actual: event.sequence,
                });
            }

            event.validate_shape()?;

            if let Some(previous) = previous_logical_time {
                if event.logical_time < previous {
                    return Err(ReplayError::LogicalTimeRegression {
                        sequence: event.sequence,
                        previous,
                        actual: event.logical_time,
                    });
                }
            }

            if event.previous_hash.as_deref() != previous_hash {
                return Err(ReplayError::PreviousHashMismatch {
                    sequence: event.sequence,
                });
            }

            let calculated = event.calculate_hash()?;
            if calculated != event.hash {
                return Err(ReplayError::HashMismatch {
                    sequence: event.sequence,
                });
            }

            previous_logical_time = Some(event.logical_time);
            previous_hash = Some(event.hash.as_str());
        }

        Ok(())
    }

    /// Returns the validated events in recording order.
    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// Returns the number of events in this log.
    pub fn len(&self) -> usize {
        self.events.len()
    }

    /// Returns true when the log contains no events.
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// Serializes the validated log as newline-delimited JSON.
    pub fn write_to<W: Write>(&self, mut writer: W) -> Result<()> {
        for event in &self.events {
            serde_json::to_writer(&mut writer, event).map_err(ReplayError::Serialization)?;
            writer.write_all(b"\n")?;
        }
        writer.flush()?;
        Ok(())
    }

    /// Applies every event in order to caller-owned state.
    ///
    /// The reducer must avoid unrecorded nondeterministic inputs and side effects
    /// if the caller requires repeatable replay.
    pub fn replay_with<S, F, E>(&self, mut state: S, mut apply: F) -> Result<S>
    where
        F: FnMut(&mut S, &Event) -> std::result::Result<(), E>,
        E: Display,
    {
        for event in &self.events {
            apply(&mut state, event).map_err(|error| ReplayError::ApplyFailed {
                sequence: event.sequence,
                message: error.to_string(),
            })?;
        }

        Ok(state)
    }
}
