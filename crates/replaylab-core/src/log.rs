use std::fmt::Display;
use std::io::{BufRead, Write};

use serde::{Serialize, de::DeserializeOwned};

use crate::{
    CausalGraph, Checkpoint, Event, ReplayError, ReplayEvidence, ReplaySource, Result,
    capture_replay,
};

/// A fully validated event log.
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
        Self::verify_suffix(events, 0, None, None)
    }

    pub(crate) fn verify_suffix<'a>(
        events: &'a [Event],
        first_sequence: u64,
        mut previous_hash: Option<&'a str>,
        mut previous_logical_time: Option<u64>,
    ) -> Result<()> {
        for (index, event) in events.iter().enumerate() {
            let expected_sequence = first_sequence
                .checked_add(index as u64)
                .ok_or(ReplayError::SequenceExhausted)?;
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

    fn event_at(&self, sequence: u64) -> Option<&Event> {
        usize::try_from(sequence)
            .ok()
            .and_then(|index| self.events.get(index))
            .filter(|event| event.sequence == sequence)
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

    /// Builds a causal dependency graph from verified event parent references.
    pub fn causal_graph(&self) -> CausalGraph {
        CausalGraph::from_log_events(&self.events)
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

    /// Captures application state immediately after the selected event.
    pub fn checkpoint<S: Serialize>(&self, sequence: u64, state: &S) -> Result<Checkpoint> {
        let event = self
            .event_at(sequence)
            .ok_or(ReplayError::CheckpointOutOfRange {
                sequence,
                len: self.events.len(),
            })?;
        Checkpoint::capture(event, state)
    }

    /// Applies events from sequence zero through the requested sequence.
    ///
    /// None replays the entire log. Some(n) includes event n.
    pub fn replay_until<S, F, E>(
        &self,
        through_sequence: Option<u64>,
        state: S,
        apply: F,
    ) -> Result<S>
    where
        F: FnMut(&mut S, &Event) -> std::result::Result<(), E>,
        E: Display,
    {
        let end = match through_sequence {
            Some(sequence) => {
                if self.event_at(sequence).is_none() {
                    return Err(ReplayError::ReplayEndOutOfRange {
                        sequence,
                        len: self.events.len(),
                    });
                }
                Some(sequence)
            }
            None => self.events.last().map(|event| event.sequence),
        };

        self.apply_range(0, end, state, apply)
    }

    /// Restores a verified checkpoint and applies events up to an inclusive end.
    ///
    /// None applies the remaining events through the end of the log.
    pub fn replay_from_checkpoint<S, F, E>(
        &self,
        checkpoint: &Checkpoint,
        through_sequence: Option<u64>,
        apply: F,
    ) -> Result<S>
    where
        S: DeserializeOwned,
        F: FnMut(&mut S, &Event) -> std::result::Result<(), E>,
        E: Display,
    {
        checkpoint.verify()?;

        let event =
            self.event_at(checkpoint.sequence())
                .ok_or(ReplayError::CheckpointOutOfRange {
                    sequence: checkpoint.sequence(),
                    len: self.events.len(),
                })?;

        if event.hash != checkpoint.event_hash() || event.logical_time != checkpoint.logical_time()
        {
            return Err(ReplayError::CheckpointEventMismatch {
                sequence: checkpoint.sequence(),
            });
        }

        let end = match through_sequence {
            Some(sequence) => {
                if sequence < checkpoint.sequence() {
                    return Err(ReplayError::ReplayEndBeforeCheckpoint {
                        checkpoint_sequence: checkpoint.sequence(),
                        requested: sequence,
                    });
                }
                if self.event_at(sequence).is_none() {
                    return Err(ReplayError::ReplayEndOutOfRange {
                        sequence,
                        len: self.events.len(),
                    });
                }
                Some(sequence)
            }
            None => self.events.last().map(|event| event.sequence),
        };

        let start = checkpoint
            .sequence()
            .checked_add(1)
            .ok_or(ReplayError::SequenceExhausted)?;
        self.apply_range(start, end, checkpoint.state::<S>()?, apply)
    }

    /// Replays the complete log and produces a verifiable before/after evidence record.
    ///
    /// Application errors are captured in the evidence along with the partial state
    /// at the failing event; malformed logs cannot reach this method because logs
    /// are verified before construction.
    pub fn replay_evidence<S, F, E>(&self, state: S, apply: F) -> Result<ReplayEvidence>
    where
        S: Serialize,
        F: FnMut(&mut S, &Event) -> std::result::Result<(), E>,
        E: Display,
    {
        capture_replay(
            ReplaySource::for_log(&self.events),
            &self.events,
            state,
            apply,
        )
    }

    fn apply_range<S, F, E>(
        &self,
        start_sequence: u64,
        end_sequence: Option<u64>,
        mut state: S,
        mut apply: F,
    ) -> Result<S>
    where
        F: FnMut(&mut S, &Event) -> std::result::Result<(), E>,
        E: Display,
    {
        let Some(end_sequence) = end_sequence else {
            return Ok(state);
        };

        if start_sequence > end_sequence {
            return Ok(state);
        }

        for event in self
            .events
            .iter()
            .filter(|event| event.sequence >= start_sequence && event.sequence <= end_sequence)
        {
            apply(&mut state, event).map_err(|error| ReplayError::ApplyFailed {
                sequence: event.sequence,
                message: error.to_string(),
            })?;
        }

        Ok(state)
    }

    /// Applies every event in order to caller-owned state.
    ///
    /// The reducer must avoid unrecorded nondeterministic inputs and side effects
    /// if the caller requires repeatable replay.
    pub fn replay_with<S, F, E>(&self, state: S, apply: F) -> Result<S>
    where
        F: FnMut(&mut S, &Event) -> std::result::Result<(), E>,
        E: Display,
    {
        self.replay_until(None, state, apply)
    }
}
