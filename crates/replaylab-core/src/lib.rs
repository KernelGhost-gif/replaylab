#![forbid(unsafe_code)]

//! Core primitives for deterministic event recording, verified replay,
//! causal analysis, branch comparison, and replay evidence.

mod branch;
mod checkpoint;
mod diff;
mod error;
mod event;
mod evidence;
mod graph;
mod log;
mod recorder;

pub use branch::ReplayBranch;
pub use checkpoint::{CHECKPOINT_FORMAT_VERSION, Checkpoint};
pub use diff::{
    BranchComparison, BranchRelation, EventDivergence, EventField, EventSnapshot,
};
pub use error::{ReplayError, Result};
pub use event::{Event, FORMAT_VERSION};
pub use evidence::{
    EVIDENCE_FORMAT_VERSION, EvidenceComparison, ReplayEvidence, ReplayOutcome, ReplaySource,
    ReplaySourceKind,
};
pub use graph::{CausalEdge, CausalGraph, CausalNode};
pub use log::ReplayLog;
pub use recorder::Recorder;

pub(crate) use evidence::capture_replay;

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use serde_json::json;

    use crate::{Checkpoint, Recorder, ReplayBranch, ReplayError, ReplayLog};

    fn counter_event_log() -> ReplayLog {
        let mut recorder = Recorder::new(Vec::new());
        recorder
            .record(
                10,
                "command",
                Vec::new(),
                json!({"operation": "increment", "amount": 3}),
            )
            .unwrap();
        recorder
            .record(
                20,
                "command",
                vec![0],
                json!({"operation": "increment", "amount": 2}),
            )
            .unwrap();
        recorder
            .record(
                30,
                "command",
                vec![0, 1],
                json!({"operation": "increment", "amount": 5}),
            )
            .unwrap();
        ReplayLog::from_reader(Cursor::new(recorder.finish().unwrap())).unwrap()
    }

    fn apply_increment(state: &mut i64, event: &crate::Event) -> Result<(), String> {
        let amount = event
            .payload
            .get("amount")
            .and_then(serde_json::Value::as_i64)
            .ok_or_else(|| "missing integer amount".to_owned())?;
        *state = state
            .checked_add(amount)
            .ok_or_else(|| "counter overflow".to_owned())?;
        Ok(())
    }

    #[test]
    fn records_and_verifies_a_hash_chain() {
        let log = counter_event_log();
        assert_eq!(log.events().len(), 3);
        assert_eq!(
            log.events()[1].previous_hash.as_deref(),
            Some(log.events()[0].hash.as_str())
        );
    }

    #[test]
    fn rejects_a_modified_payload() {
        let log = counter_event_log();
        let mut events = log.events().to_vec();
        events[0].payload = json!({"amount": 300});

        let error = ReplayLog::from_events(events).unwrap_err();
        assert!(matches!(error, ReplayError::HashMismatch { sequence: 0 }));
    }

    #[test]
    fn rejects_logical_time_regression() {
        let mut recorder = Recorder::new(Vec::new());
        recorder
            .record(12, "observation", Vec::new(), json!({}))
            .unwrap();

        let error = recorder
            .record(11, "observation", Vec::new(), json!({}))
            .unwrap_err();

        assert!(matches!(
            error,
            ReplayError::LogicalTimeRegression {
                sequence: 1,
                previous: 12,
                actual: 11
            }
        ));
    }

    #[test]
    fn rejects_non_ancestor_parent_references() {
        let mut recorder = Recorder::new(Vec::new());
        let error = recorder
            .record(1, "command", vec![0], json!({}))
            .unwrap_err();

        assert!(matches!(
            error,
            ReplayError::InvalidParents { sequence: 0, .. }
        ));
    }

    #[test]
    fn replay_api_applies_events_in_recording_order() {
        let log = counter_event_log();
        let total = log.replay_with(0_i64, apply_increment).unwrap();
        assert_eq!(total, 10);
    }

    #[test]
    fn rejects_blank_records_instead_of_silently_skipping_them() {
        let error = ReplayLog::from_reader(Cursor::new(b"\n".to_vec())).unwrap_err();
        assert!(matches!(error, ReplayError::EmptyLine { line: 1 }));
    }

    #[test]
    fn rejects_a_truncated_or_malformed_record() {
        let error = ReplayLog::from_reader(Cursor::new(b"{\"version\":".to_vec())).unwrap_err();
        assert!(matches!(error, ReplayError::InvalidJson { line: 1, .. }));
    }

    #[test]
    fn checkpoint_round_trip_restores_state_and_bounds_replay() {
        let log = counter_event_log();
        let checkpoint = log.checkpoint(0, &3_i64).unwrap();

        let mut encoded = Vec::new();
        checkpoint.write_to(&mut encoded).unwrap();
        let restored = Checkpoint::from_reader(Cursor::new(encoded)).unwrap();

        let partial = log
            .replay_from_checkpoint(&restored, Some(1), apply_increment)
            .unwrap();
        let complete = log
            .replay_from_checkpoint(&restored, None, apply_increment)
            .unwrap();

        assert_eq!(partial, 5);
        assert_eq!(complete, 10);
    }

    #[test]
    fn checkpoint_is_bound_to_its_exact_event() {
        let log = counter_event_log();
        let mut recorder = Recorder::new(Vec::new());
        recorder
            .record(10, "command", Vec::new(), json!({"amount": 99}))
            .unwrap();
        let other_log = ReplayLog::from_reader(Cursor::new(recorder.finish().unwrap())).unwrap();
        let checkpoint = log.checkpoint(0, &3_i64).unwrap();

        let error = other_log
            .replay_from_checkpoint(&checkpoint, None, apply_increment)
            .unwrap_err();
        assert!(matches!(
            error,
            ReplayError::CheckpointEventMismatch { sequence: 0 }
        ));
    }

    #[test]
    fn checkpoint_digest_detects_modified_snapshot_state() {
        let checkpoint = counter_event_log().checkpoint(0, &3_i64).unwrap();
        let mut encoded = serde_json::to_value(&checkpoint).unwrap();
        encoded["state"] = json!(300);

        let error = Checkpoint::from_reader(Cursor::new(serde_json::to_vec(&encoded).unwrap()))
            .unwrap_err();
        assert!(matches!(error, ReplayError::CheckpointHashMismatch));
    }

    #[test]
    fn replay_rejects_an_end_before_the_checkpoint() {
        let log = counter_event_log();
        let checkpoint = log.checkpoint(1, &5_i64).unwrap();

        let error = log
            .replay_from_checkpoint(&checkpoint, Some(0), apply_increment)
            .unwrap_err();
        assert!(matches!(
            error,
            ReplayError::ReplayEndBeforeCheckpoint {
                checkpoint_sequence: 1,
                requested: 0
            }
        ));
    }

    #[test]
    fn branch_continues_sequence_and_hash_chain_from_checkpoint() {
        let log = counter_event_log();
        let checkpoint = log.checkpoint(1, &5_i64).unwrap();

        let mut recorder = Recorder::from_checkpoint(Vec::new(), &checkpoint).unwrap();
        recorder
            .record(
                40,
                "command",
                vec![0, 1],
                json!({"operation": "increment", "amount": 7}),
            )
            .unwrap();
        let branch_bytes = recorder.finish().unwrap();

        let branch = ReplayBranch::from_reader(checkpoint, Cursor::new(branch_bytes)).unwrap();
        let final_state = branch.replay_with(apply_increment).unwrap();

        assert_eq!(branch.events()[0].sequence, 2);
        assert_eq!(final_state, 12);
    }

    #[test]
    fn branch_rejects_a_suffix_with_a_broken_anchor() {
        let log = counter_event_log();
        let checkpoint = log.checkpoint(1, &5_i64).unwrap();

        let mut recorder = Recorder::from_checkpoint(Vec::new(), &checkpoint).unwrap();
        recorder
            .record(40, "command", vec![1], json!({"amount": 1}))
            .unwrap();
        let bytes = recorder.finish().unwrap();

        let first_line = std::str::from_utf8(&bytes).unwrap().lines().next().unwrap();
        let mut value: serde_json::Value = serde_json::from_str(first_line).unwrap();
        value["previous_hash"] = json!("00".repeat(32));
        let tampered: crate::Event = serde_json::from_value(value).unwrap();

        let error = ReplayBranch::from_events(checkpoint, vec![tampered]).unwrap_err();
        assert!(matches!(
            error,
            ReplayError::PreviousHashMismatch { sequence: 2 }
        ));
    }

    #[test]
    fn bounded_replay_rejects_out_of_range_sequences() {
        let log = counter_event_log();

        let error = log
            .replay_until(Some(99), 0_i64, apply_increment)
            .unwrap_err();
        assert!(matches!(
            error,
            ReplayError::ReplayEndOutOfRange {
                sequence: 99,
                len: 3
            }
        ));
    }
}

#[cfg(test)]
mod analysis_tests;
