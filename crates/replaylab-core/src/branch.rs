use std::fmt::Display;
use std::io::{BufRead, Write};

use serde::{Serialize, de::DeserializeOwned};

use crate::{
    CausalGraph, Checkpoint, Event, ReplayError, ReplayEvidence, ReplayLog, ReplaySource, Result,
    capture_replay,
};

/// A replay branch is an event suffix anchored to a verified checkpoint.
///
/// The branch file stores only the suffix. Keep its checkpoint alongside it;
/// replay verifies the checkpoint digest and the first event's hash link.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplayBranch {
    checkpoint: Checkpoint,
    events: Vec<Event>,
}

impl ReplayBranch {
    /// Parses and verifies a newline-delimited event suffix.
    pub fn from_reader<R: BufRead>(checkpoint: Checkpoint, mut reader: R) -> Result<Self> {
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

        Self::from_events(checkpoint, events)
    }

    /// Validates a branch suffix against its parent checkpoint.
    pub fn from_events(checkpoint: Checkpoint, events: Vec<Event>) -> Result<Self> {
        checkpoint.verify()?;
        let next_sequence = checkpoint
            .sequence()
            .checked_add(1)
            .ok_or(ReplayError::SequenceExhausted)?;

        ReplayLog::verify_suffix(
            &events,
            next_sequence,
            Some(checkpoint.event_hash()),
            Some(checkpoint.logical_time()),
        )?;

        Ok(Self { checkpoint, events })
    }

    /// Returns the checkpoint from which this branch diverges.
    pub fn checkpoint(&self) -> &Checkpoint {
        &self.checkpoint
    }

    /// Returns the validated events in this branch.
    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// Returns the number of events in this branch suffix.
    pub fn len(&self) -> usize {
        self.events.len()
    }

    /// Returns true when the branch has no new events.
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// Builds a causal graph for the suffix and its checkpoint anchor.
    ///
    /// Parent references earlier than the checkpoint are represented as external
    /// placeholders because the full root history is not stored in a branch file.
    pub fn causal_graph(&self) -> CausalGraph {
        CausalGraph::from_branch_events(&self.checkpoint, &self.events)
    }

    /// Writes only the branch suffix as newline-delimited JSON.
    pub fn write_to<W: Write>(&self, mut writer: W) -> Result<()> {
        self.checkpoint.verify()?;
        for event in &self.events {
            serde_json::to_writer(&mut writer, event).map_err(ReplayError::Serialization)?;
            writer.write_all(b"\n")?;
        }
        writer.flush()?;
        Ok(())
    }

    /// Restores checkpoint state and applies the validated branch suffix.
    pub fn replay_with<S, F, E>(&self, mut apply: F) -> Result<S>
    where
        S: DeserializeOwned,
        F: FnMut(&mut S, &Event) -> std::result::Result<(), E>,
        E: Display,
    {
        self.checkpoint.verify()?;
        let mut state = self.checkpoint.state::<S>()?;

        for event in &self.events {
            apply(&mut state, event).map_err(|error| ReplayError::ApplyFailed {
                sequence: event.sequence,
                message: error.to_string(),
            })?;
        }

        Ok(state)
    }

    /// Replays this branch and captures its final or partial state as evidence.
    pub fn replay_evidence<S, F, E>(&self, apply: F) -> Result<ReplayEvidence>
    where
        S: DeserializeOwned + Serialize,
        F: FnMut(&mut S, &Event) -> std::result::Result<(), E>,
        E: Display,
    {
        self.checkpoint.verify()?;
        let state = self.checkpoint.state::<S>()?;
        let source = ReplaySource::for_branch(
            self.checkpoint.sequence(),
            self.checkpoint.event_hash(),
            &self.events,
        );
        capture_replay(source, &self.events, state, apply)
    }
}
