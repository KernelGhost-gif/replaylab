#![forbid(unsafe_code)]

//! Core primitives for deterministic event recording and verified replay.

mod error;
mod event;
mod log;
mod recorder;

pub use error::{ReplayError, Result};
pub use event::{Event, FORMAT_VERSION};
pub use log::ReplayLog;
pub use recorder::Recorder;

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use serde_json::json;

    use crate::{ReplayError, ReplayLog, Recorder};

    #[test]
    fn records_and_verifies_a_hash_chain() {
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

        let bytes = recorder.finish().unwrap();
        let log = ReplayLog::from_reader(Cursor::new(bytes)).unwrap();

        assert_eq!(log.events().len(), 2);
        assert_eq!(
            log.events()[1].previous_hash.as_deref(),
            Some(log.events()[0].hash.as_str())
        );
    }

    #[test]
    fn rejects_a_modified_payload() {
        let mut recorder = Recorder::new(Vec::new());
        recorder
            .record(1, "command", Vec::new(), json!({"amount": 3}))
            .unwrap();

        let bytes = recorder.finish().unwrap();
        let log = ReplayLog::from_reader(Cursor::new(bytes)).unwrap();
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
    fn replays_events_through_a_deterministic_reducer() {
        let mut recorder = Recorder::new(Vec::new());
        recorder
            .record(
                1,
                "command",
                Vec::new(),
                json!({"operation": "increment", "amount": 3}),
            )
            .unwrap();
        recorder
            .record(
                2,
                "command",
                vec![0],
                json!({"operation": "increment", "amount": 2}),
            )
            .unwrap();

        let bytes = recorder.finish().unwrap();
        let log = ReplayLog::from_reader(Cursor::new(bytes)).unwrap();

        let total = log
            .replay_with(0_i64, |state, event| {
                let amount = event
                    .payload
                    .get("amount")
                    .and_then(serde_json::Value::as_i64)
                    .ok_or_else(|| "command is missing an integer amount".to_owned())?;
                let updated = state
                    .checked_add(amount)
                    .ok_or_else(|| "counter overflow".to_owned())?;
                *state = updated;
                Ok::<(), String>(())
            })
            .unwrap();

        assert_eq!(total, 5);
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
}
