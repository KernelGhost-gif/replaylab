use std::collections::BTreeSet;
use std::fmt::Display;
use std::io::{Read, Write};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Event, ReplayError, Result};

/// Current serialized replay-evidence format version.
pub const EVIDENCE_FORMAT_VERSION: u16 = 1;
const MAX_CHANGED_PATHS: usize = 256;

/// Identifies the verified event history used to produce replay evidence.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReplaySource {
    pub kind: ReplaySourceKind,
    pub checkpoint_sequence: Option<u64>,
    pub checkpoint_hash: Option<String>,
    pub first_sequence: Option<u64>,
    pub last_sequence: Option<u64>,
    pub event_count: usize,
    pub terminal_event_hash: Option<String>,
}

/// Kind of execution history summarized by an evidence record.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReplaySourceKind {
    Log,
    Branch,
}

/// Outcome of running a deterministic reducer over a history.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReplayOutcome {
    Completed,
    Failed { sequence: u64, message: String },
}

impl ReplayOutcome {
    pub fn is_completed(&self) -> bool {
        matches!(self, Self::Completed)
    }
}

/// Integrity-checked evidence from one replay attempt.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ReplayEvidence {
    version: u16,
    source: ReplaySource,
    outcome: ReplayOutcome,
    final_state: Value,
    final_state_hash: String,
    hash: String,
}

#[derive(Serialize)]
struct EvidenceHashMaterial<'a> {
    version: u16,
    source: &'a ReplaySource,
    outcome: &'a ReplayOutcome,
    final_state: &'a Value,
    final_state_hash: &'a str,
}

/// Comparison between two integrity-checked replay evidence records.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct EvidenceComparison {
    pub same_source: bool,
    pub same_outcome: bool,
    pub same_final_state: bool,
    pub before_state_hash: String,
    pub after_state_hash: String,
    /// Changed JSON Pointers, capped to keep reports bounded.
    pub changed_state_paths: Vec<String>,
    pub changed_paths_truncated: bool,
}

impl ReplayEvidence {
    pub(crate) fn capture<S: Serialize>(
        source: ReplaySource,
        outcome: ReplayOutcome,
        final_state: &S,
    ) -> Result<Self> {
        let final_state = serde_json::to_value(final_state).map_err(ReplayError::Serialization)?;
        let final_state_hash = hash_json(&final_state)?;
        let mut evidence = Self {
            version: EVIDENCE_FORMAT_VERSION,
            source,
            outcome,
            final_state,
            final_state_hash,
            hash: String::new(),
        };
        evidence.hash = evidence.calculate_hash()?;
        evidence.verify()?;
        Ok(evidence)
    }

    /// Reads one JSON evidence document and verifies its digests.
    pub fn from_reader<R: Read>(mut reader: R) -> Result<Self> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes)?;
        let evidence: Self = serde_json::from_slice(&bytes).map_err(ReplayError::Serialization)?;
        evidence.verify()?;
        Ok(evidence)
    }

    /// Writes one JSON evidence document followed by a newline.
    pub fn write_to<W: Write>(&self, mut writer: W) -> Result<()> {
        self.verify()?;
        serde_json::to_writer(&mut writer, self).map_err(ReplayError::Serialization)?;
        writer.write_all(b"\n")?;
        writer.flush()?;
        Ok(())
    }

    /// Verifies format version, source metadata, state digest, and evidence digest.
    pub fn verify(&self) -> Result<()> {
        if self.version != EVIDENCE_FORMAT_VERSION {
            return Err(ReplayError::UnsupportedEvidenceVersion {
                actual: self.version,
                expected: EVIDENCE_FORMAT_VERSION,
            });
        }

        if self.source.event_count == 0 {
            if self.source.first_sequence.is_some()
                || self.source.last_sequence.is_some()
                || self.source.terminal_event_hash.is_some()
            {
                return Err(ReplayError::InvalidEvidence {
                    reason: "empty history must not contain event range or terminal hash",
                });
            }
        } else {
            let first = self
                .source
                .first_sequence
                .ok_or(ReplayError::InvalidEvidence {
                    reason: "non-empty history must include a first sequence",
                })?;
            let last = self
                .source
                .last_sequence
                .ok_or(ReplayError::InvalidEvidence {
                    reason: "non-empty history must include a last sequence",
                })?;
            let count = u64::try_from(self.source.event_count).map_err(|_| {
                ReplayError::InvalidEvidence {
                    reason: "event count does not fit in the event sequence type",
                }
            })?;
            let expected_last =
                first
                    .checked_add(count - 1)
                    .ok_or(ReplayError::InvalidEvidence {
                        reason: "event sequence range overflows",
                    })?;
            if last != expected_last {
                return Err(ReplayError::InvalidEvidence {
                    reason: "event range does not match event count",
                });
            }
            if self.source.terminal_event_hash.is_none() {
                return Err(ReplayError::InvalidEvidence {
                    reason: "non-empty history must include a terminal event hash",
                });
            }
        }

        match self.source.kind {
            ReplaySourceKind::Log => {
                if self.source.checkpoint_sequence.is_some()
                    || self.source.checkpoint_hash.is_some()
                {
                    return Err(ReplayError::InvalidEvidence {
                        reason: "root log evidence must not claim a checkpoint anchor",
                    });
                }
                if self.source.event_count > 0 && self.source.first_sequence != Some(0) {
                    return Err(ReplayError::InvalidEvidence {
                        reason: "root log evidence must start at sequence zero",
                    });
                }
            }
            ReplaySourceKind::Branch => {
                let checkpoint_sequence =
                    self.source
                        .checkpoint_sequence
                        .ok_or(ReplayError::InvalidEvidence {
                            reason: "branch evidence must identify its checkpoint sequence",
                        })?;
                let checkpoint_hash =
                    self.source
                        .checkpoint_hash
                        .as_deref()
                        .ok_or(ReplayError::InvalidEvidence {
                            reason: "branch evidence must identify its checkpoint hash",
                        })?;
                if self.source.event_count > 0 {
                    let first =
                        checkpoint_sequence
                            .checked_add(1)
                            .ok_or(ReplayError::InvalidEvidence {
                                reason: "branch checkpoint sequence is exhausted",
                            })?;
                    if self.source.first_sequence != Some(first) {
                        return Err(ReplayError::InvalidEvidence {
                            reason: "branch event range must start after its checkpoint",
                        });
                    }
                }
                if !is_lower_hex_digest(checkpoint_hash) {
                    return Err(ReplayError::InvalidEvidence {
                        reason: "checkpoint hash must be a 64-character lowercase digest",
                    });
                }
            }
        }

        if let Some(hash) = &self.source.terminal_event_hash {
            if !is_lower_hex_digest(hash) {
                return Err(ReplayError::InvalidEvidence {
                    reason: "terminal event hash must be a 64-character lowercase digest",
                });
            }
        }
        if !is_lower_hex_digest(&self.final_state_hash) || !is_lower_hex_digest(&self.hash) {
            return Err(ReplayError::InvalidEvidence {
                reason: "evidence digests must be 64-character lowercase hexadecimal strings",
            });
        }
        if hash_json(&self.final_state)? != self.final_state_hash {
            return Err(ReplayError::EvidenceStateHashMismatch);
        }
        if self.calculate_hash()? != self.hash {
            return Err(ReplayError::EvidenceHashMismatch);
        }
        Ok(())
    }

    fn calculate_hash(&self) -> Result<String> {
        let material = EvidenceHashMaterial {
            version: self.version,
            source: &self.source,
            outcome: &self.outcome,
            final_state: &self.final_state,
            final_state_hash: &self.final_state_hash,
        };
        let bytes = serde_json::to_vec(&material).map_err(ReplayError::Serialization)?;
        Ok(blake3::hash(&bytes).to_hex().to_string())
    }

    /// Returns source-history metadata.
    pub fn source(&self) -> &ReplaySource {
        &self.source
    }

    /// Returns whether the reducer completed without an application error.
    pub fn outcome(&self) -> &ReplayOutcome {
        &self.outcome
    }

    /// Returns the serialized final or partial state.
    pub fn final_state(&self) -> &Value {
        &self.final_state
    }

    /// Returns the digest of the serialized final or partial state.
    pub fn final_state_hash(&self) -> &str {
        &self.final_state_hash
    }

    /// Returns this evidence document's integrity digest.
    pub fn hash(&self) -> &str {
        &self.hash
    }

    /// Compares outcome and final state, reporting changed JSON Pointer paths.
    pub fn compare(&self, after: &Self) -> Result<EvidenceComparison> {
        self.verify()?;
        after.verify()?;

        let mut changed_paths = Vec::new();
        let mut truncated = false;
        collect_json_differences(
            &self.final_state,
            &after.final_state,
            "",
            &mut changed_paths,
            &mut truncated,
        );

        Ok(EvidenceComparison {
            same_source: self.source == after.source,
            same_outcome: self.outcome == after.outcome,
            same_final_state: self.final_state == after.final_state,
            before_state_hash: self.final_state_hash.clone(),
            after_state_hash: after.final_state_hash.clone(),
            changed_state_paths: changed_paths,
            changed_paths_truncated: truncated,
        })
    }
}

impl ReplaySource {
    pub(crate) fn for_log(events: &[Event]) -> Self {
        Self {
            kind: ReplaySourceKind::Log,
            checkpoint_sequence: None,
            checkpoint_hash: None,
            first_sequence: events.first().map(|event| event.sequence),
            last_sequence: events.last().map(|event| event.sequence),
            event_count: events.len(),
            terminal_event_hash: events.last().map(|event| event.hash.clone()),
        }
    }

    pub(crate) fn for_branch(
        checkpoint_sequence: u64,
        checkpoint_hash: &str,
        events: &[Event],
    ) -> Self {
        Self {
            kind: ReplaySourceKind::Branch,
            checkpoint_sequence: Some(checkpoint_sequence),
            checkpoint_hash: Some(checkpoint_hash.to_owned()),
            first_sequence: events.first().map(|event| event.sequence),
            last_sequence: events.last().map(|event| event.sequence),
            event_count: events.len(),
            terminal_event_hash: events.last().map(|event| event.hash.clone()),
        }
    }
}

pub(crate) fn capture_replay<S, F, E>(
    source: ReplaySource,
    events: &[Event],
    mut state: S,
    mut apply: F,
) -> Result<ReplayEvidence>
where
    S: Serialize,
    F: FnMut(&mut S, &Event) -> std::result::Result<(), E>,
    E: Display,
{
    let mut outcome = ReplayOutcome::Completed;
    for event in events {
        if let Err(error) = apply(&mut state, event) {
            outcome = ReplayOutcome::Failed {
                sequence: event.sequence,
                message: error.to_string(),
            };
            break;
        }
    }
    ReplayEvidence::capture(source, outcome, &state)
}

fn hash_json(value: &Value) -> Result<String> {
    let bytes = serde_json::to_vec(value).map_err(ReplayError::Serialization)?;
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

fn is_lower_hex_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn collect_json_differences(
    before: &Value,
    after: &Value,
    path: &str,
    output: &mut Vec<String>,
    truncated: &mut bool,
) {
    if before == after || *truncated {
        return;
    }
    if output.len() >= MAX_CHANGED_PATHS {
        *truncated = true;
        return;
    }

    match (before, after) {
        (Value::Object(left), Value::Object(right)) => {
            // Own and sort the union of keys. This keeps traversal stable and
            // avoids coupling the recursion to either map's key storage.
            let mut keys: Vec<String> = left.keys().cloned().collect();
            keys.extend(right.keys().filter(|key| !left.contains_key(*key)).cloned());
            keys.sort_unstable();

            for key in keys {
                let child_path = format!("{}/{}", path, escape_json_pointer(&key));
                match (left.get(&key), right.get(&key)) {
                    (Some(left_value), Some(right_value)) => collect_json_differences(
                        left_value,
                        right_value,
                        &child_path,
                        output,
                        truncated,
                    ),
                    _ => {
                        if output.len() >= MAX_CHANGED_PATHS {
                            *truncated = true;
                            return;
                        }
                        output.push(child_path);
                    }
                }
                if *truncated {
                    return;
                }
            }
        }
        (Value::Array(left), Value::Array(right)) => {
            let common = left.len().min(right.len());
            for index in 0..common {
                collect_json_differences(
                    &left[index],
                    &right[index],
                    &format!("{path}/{index}"),
                    output,
                    truncated,
                );
                if *truncated {
                    return;
                }
            }
            for index in common..left.len().max(right.len()) {
                if output.len() >= MAX_CHANGED_PATHS {
                    *truncated = true;
                    return;
                }
                output.push(format!("{path}/{index}"));
            }
        }
        _ => output.push(path.to_owned()),
    }
}

fn escape_json_pointer(value: &str) -> String {
    value.replace('~', "~0").replace('/', "~1")
}
