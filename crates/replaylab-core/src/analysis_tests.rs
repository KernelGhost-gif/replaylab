use std::io::Cursor;

use serde::{Deserialize, Serialize};
use serde_json::{Map, json};

use crate::{
    BranchRelation, Checkpoint, EventField, Recorder, ReplayBranch, ReplayError, ReplayEvidence,
    ReplayLog,
};

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
struct Counter {
    value: i64,
}

fn apply_counter(state: &mut Counter, event: &crate::Event) -> Result<(), String> {
    if event.kind != "command" {
        return Ok(());
    }
    let amount = event
        .payload
        .get("amount")
        .and_then(serde_json::Value::as_i64)
        .ok_or_else(|| "missing integer amount".to_owned())?;
    state.value = state
        .value
        .checked_add(amount)
        .ok_or_else(|| "counter overflow".to_owned())?;
    Ok(())
}

fn root_log() -> ReplayLog {
    let mut recorder = Recorder::new(Vec::new());
    recorder
        .record(10, "command", Vec::new(), json!({"amount": 3}))
        .unwrap();
    ReplayLog::from_reader(Cursor::new(recorder.finish().unwrap())).unwrap()
}

fn checkpoint() -> Checkpoint {
    root_log().checkpoint(0, &Counter { value: 3 }).unwrap()
}

fn branch_with(divergent_amount: i64) -> ReplayBranch {
    let checkpoint = checkpoint();
    let mut recorder = Recorder::from_checkpoint(Vec::new(), &checkpoint).unwrap();
    recorder
        .record(20, "command", vec![0], json!({"amount": 2}))
        .unwrap();
    recorder
        .record(30, "command", vec![1], json!({"amount": divergent_amount}))
        .unwrap();
    ReplayBranch::from_reader(checkpoint, Cursor::new(recorder.finish().unwrap())).unwrap()
}

fn short_branch() -> ReplayBranch {
    let checkpoint = checkpoint();
    let mut recorder = Recorder::from_checkpoint(Vec::new(), &checkpoint).unwrap();
    recorder
        .record(20, "command", vec![0], json!({"amount": 2}))
        .unwrap();
    ReplayBranch::from_reader(checkpoint, Cursor::new(recorder.finish().unwrap())).unwrap()
}

#[test]
fn causal_graph_builds_edges_and_transitive_queries() {
    let branch = branch_with(7);
    let graph = branch.causal_graph();

    assert_eq!(graph.node_count(), 3);
    assert_eq!(graph.edge_count(), 2);
    assert_eq!(graph.ancestors_of(2).unwrap(), vec![0, 1]);
    assert_eq!(graph.descendants_of(0).unwrap(), vec![1, 2]);
    assert!(graph.is_ancestor(0, 2).unwrap());
    assert_eq!(graph.shortest_path(0, 2).unwrap(), Some(vec![0, 1, 2]));
    assert_eq!(
        graph.edges(),
        vec![
            crate::CausalEdge {
                parent_sequence: 0,
                child_sequence: 1
            },
            crate::CausalEdge {
                parent_sequence: 1,
                child_sequence: 2
            }
        ]
    );
}

#[test]
fn causal_graph_returns_none_when_nodes_are_not_connected() {
    let checkpoint = checkpoint();
    let mut recorder = Recorder::from_checkpoint(Vec::new(), &checkpoint).unwrap();
    recorder
        .record(20, "independent", Vec::new(), json!({}))
        .unwrap();
    let branch =
        ReplayBranch::from_reader(checkpoint, Cursor::new(recorder.finish().unwrap())).unwrap();

    assert_eq!(branch.causal_graph().shortest_path(0, 1).unwrap(), None);
}

#[test]
fn branch_graph_marks_unavailable_pre_checkpoint_events_as_external() {
    let mut recorder = Recorder::new(Vec::new());
    recorder
        .record(1, "command", Vec::new(), json!({"amount": 1}))
        .unwrap();
    recorder
        .record(2, "command", vec![0], json!({"amount": 2}))
        .unwrap();
    let log = ReplayLog::from_reader(Cursor::new(recorder.finish().unwrap())).unwrap();
    let checkpoint = log.checkpoint(1, &Counter { value: 3 }).unwrap();

    let mut branch_recorder = Recorder::from_checkpoint(Vec::new(), &checkpoint).unwrap();
    branch_recorder
        .record(3, "command", vec![0, 1], json!({"amount": 4}))
        .unwrap();
    let branch =
        ReplayBranch::from_reader(checkpoint, Cursor::new(branch_recorder.finish().unwrap()))
            .unwrap();

    let graph = branch.causal_graph();
    let external = graph.node(0).unwrap();
    assert!(external.external_reference);
    assert!(!external.checkpoint_anchor);
    assert!(graph.node(1).unwrap().checkpoint_anchor);
    assert_eq!(graph.ancestors_of(2).unwrap(), vec![0, 1]);
}

#[test]
fn causal_graph_rejects_unknown_query_nodes() {
    let graph = root_log().causal_graph();
    assert!(matches!(
        graph.ancestors_of(55),
        Err(ReplayError::UnknownCausalNode { sequence: 55 })
    ));
}

#[test]
fn branch_comparison_finds_earliest_semantic_divergence_and_causal_frontier() {
    let left = branch_with(7);
    let right = branch_with(9);
    let report = left.compare(&right).unwrap();

    assert_eq!(report.relation, BranchRelation::Diverged);
    assert_eq!(report.common_prefix_events, 1);
    let divergence = report.divergence.unwrap();
    assert_eq!(divergence.sequence, 2);
    assert_eq!(divergence.changed_fields, vec![EventField::Payload]);
    assert!(divergence.chain_hash_changed);
    assert_eq!(divergence.shared_causal_ancestors, vec![0, 1]);
    assert_eq!(divergence.shared_causal_frontier, vec![1]);
    assert!(divergence.left_only_causal_ancestors.is_empty());
    assert!(divergence.right_only_causal_ancestors.is_empty());
    assert_eq!(divergence.left.payload, json!({"amount": 7}));
    assert_eq!(divergence.right.payload, json!({"amount": 9}));
}

#[test]
fn branch_comparison_reports_branch_specific_causal_ancestors() {
    let checkpoint = checkpoint();

    let mut left_recorder = Recorder::from_checkpoint(Vec::new(), &checkpoint).unwrap();
    left_recorder
        .record(20, "command", vec![0], json!({"amount": 2}))
        .unwrap();
    left_recorder
        .record(30, "command", vec![1], json!({"amount": 7}))
        .unwrap();

    let mut right_recorder = Recorder::from_checkpoint(Vec::new(), &checkpoint).unwrap();
    right_recorder
        .record(20, "command", vec![0], json!({"amount": 2}))
        .unwrap();
    right_recorder
        .record(30, "command", vec![0], json!({"amount": 9}))
        .unwrap();

    let left = ReplayBranch::from_reader(
        checkpoint.clone(),
        Cursor::new(left_recorder.finish().unwrap()),
    )
    .unwrap();
    let right =
        ReplayBranch::from_reader(checkpoint, Cursor::new(right_recorder.finish().unwrap()))
            .unwrap();
    let divergence = left.compare(&right).unwrap().divergence.unwrap();

    assert_eq!(
        divergence.changed_fields,
        vec![EventField::Parents, EventField::Payload]
    );
    assert_eq!(divergence.shared_causal_ancestors, vec![0]);
    assert_eq!(divergence.shared_causal_frontier, vec![0]);
    assert_eq!(divergence.left_only_causal_ancestors, vec![1]);
    assert!(divergence.right_only_causal_ancestors.is_empty());
}

#[test]
fn branch_comparison_reports_each_semantic_field_change() {
    let checkpoint = checkpoint();

    let mut left_recorder = Recorder::from_checkpoint(Vec::new(), &checkpoint).unwrap();
    left_recorder
        .record(20, "command", vec![0], json!({"amount": 2}))
        .unwrap();

    let mut right_recorder = Recorder::from_checkpoint(Vec::new(), &checkpoint).unwrap();
    right_recorder
        .record(21, "observation", Vec::new(), json!({"amount": 8}))
        .unwrap();

    let left = ReplayBranch::from_reader(
        checkpoint.clone(),
        Cursor::new(left_recorder.finish().unwrap()),
    )
    .unwrap();
    let right =
        ReplayBranch::from_reader(checkpoint, Cursor::new(right_recorder.finish().unwrap()))
            .unwrap();
    let divergence = left.compare(&right).unwrap().divergence.unwrap();

    assert_eq!(
        divergence.changed_fields,
        vec![
            EventField::LogicalTime,
            EventField::Kind,
            EventField::Parents,
            EventField::Payload
        ]
    );
    assert!(divergence.shared_causal_ancestors.is_empty());
    assert!(divergence.shared_causal_frontier.is_empty());
}

#[test]
fn branch_comparison_distinguishes_identical_and_prefix_histories() {
    let left = branch_with(7);
    let identical = branch_with(7);
    assert_eq!(
        left.compare(&identical).unwrap().relation,
        BranchRelation::Identical
    );

    let short = short_branch();
    let extension = left.compare(&short).unwrap();
    assert_eq!(extension.relation, BranchRelation::LeftExtendsRight);
    assert_eq!(extension.common_prefix_events, 1);
    assert!(extension.divergence.is_none());

    let reverse = short.compare(&left).unwrap();
    assert_eq!(reverse.relation, BranchRelation::RightExtendsLeft);
}

#[test]
fn branch_comparison_rejects_different_checkpoint_states() {
    let mut recorder = Recorder::new(Vec::new());
    recorder
        .record(10, "command", Vec::new(), json!({"amount": 3}))
        .unwrap();
    let log = ReplayLog::from_reader(Cursor::new(recorder.finish().unwrap())).unwrap();

    let checkpoint_a = log.checkpoint(0, &Counter { value: 3 }).unwrap();
    let checkpoint_b = log.checkpoint(0, &Counter { value: 300 }).unwrap();

    let left = ReplayBranch::from_events(checkpoint_a, Vec::new()).unwrap();
    let right = ReplayBranch::from_events(checkpoint_b, Vec::new()).unwrap();
    assert!(matches!(
        left.compare(&right),
        Err(ReplayError::BranchBaseMismatch)
    ));
}

#[test]
fn replay_evidence_round_trips_and_compares_state_paths() {
    let before = branch_with(7).replay_evidence(apply_counter).unwrap();
    let after = branch_with(9).replay_evidence(apply_counter).unwrap();

    let mut encoded = Vec::new();
    before.write_to(&mut encoded).unwrap();
    let restored = ReplayEvidence::from_reader(Cursor::new(encoded)).unwrap();
    let diff = restored.compare(&after).unwrap();

    assert!(!diff.same_source);
    assert!(diff.same_outcome);
    assert!(!diff.same_final_state);
    assert_eq!(diff.changed_state_paths, vec!["/value"]);
    assert!(!diff.changed_paths_truncated);
    assert_eq!(restored.final_state(), &json!({"value": 12}));
    assert_eq!(after.final_state(), &json!({"value": 14}));
}

#[test]
fn replay_evidence_records_application_failure_and_partial_state() {
    let log = root_log();
    let evidence = log
        .replay_evidence(Counter::default(), |state, _event| {
            state.value = 41;
            Err::<(), _>("synthetic reducer failure")
        })
        .unwrap();

    assert_eq!(
        evidence.outcome(),
        &crate::ReplayOutcome::Failed {
            sequence: 0,
            message: "synthetic reducer failure".to_owned()
        }
    );
    assert_eq!(evidence.final_state(), &json!({"value": 41}));
}

#[test]
fn evidence_verifier_rejects_modified_state() {
    let evidence = root_log()
        .replay_evidence(Counter::default(), apply_counter)
        .unwrap();
    let mut value = serde_json::to_value(&evidence).unwrap();
    value["final_state"]["value"] = json!(999);

    let error =
        ReplayEvidence::from_reader(Cursor::new(serde_json::to_vec(&value).unwrap())).unwrap_err();
    assert!(matches!(error, ReplayError::EvidenceStateHashMismatch));
}

#[test]
fn evidence_verifier_rejects_inconsistent_source_ranges() {
    let evidence = root_log()
        .replay_evidence(Counter::default(), apply_counter)
        .unwrap();
    let mut value = serde_json::to_value(&evidence).unwrap();
    value["source"]["last_sequence"] = json!(10);

    let error =
        ReplayEvidence::from_reader(Cursor::new(serde_json::to_vec(&value).unwrap())).unwrap_err();
    assert!(matches!(
        error,
        ReplayError::InvalidEvidence {
            reason: "event range does not match event count"
        }
    ));
}

#[test]
fn evidence_changed_paths_escape_json_pointer_tokens() {
    let log = root_log();
    let before = log
        .replay_evidence(
            json!({"a/b": 0, "x~y": {"flag": false}}),
            |state, _event| {
                *state = json!({"a/b": 1, "x~y": {"flag": true}});
                Ok::<(), String>(())
            },
        )
        .unwrap();
    let after = log
        .replay_evidence(
            json!({"a/b": 0, "x~y": {"flag": false}}),
            |state, _event| {
                *state = json!({"a/b": 2, "x~y": {"flag": false}});
                Ok::<(), String>(())
            },
        )
        .unwrap();

    let diff = before.compare(&after).unwrap();
    assert_eq!(diff.changed_state_paths, vec!["/a~1b", "/x~0y/flag"]);
}

#[test]
fn evidence_changed_path_report_is_bounded_and_marks_truncation() {
    let log = root_log();
    let before = log
        .replay_evidence(json!({}), |_state, _event| Ok::<(), String>(()))
        .unwrap();
    let after = log
        .replay_evidence(json!({}), |state, _event| {
            let mut object = Map::new();
            for index in 0..300 {
                object.insert(format!("field-{index:03}"), json!(index));
            }
            *state = serde_json::Value::Object(object);
            Ok::<(), String>(())
        })
        .unwrap();

    let diff = before.compare(&after).unwrap();
    assert_eq!(diff.changed_state_paths.len(), 256);
    assert!(diff.changed_paths_truncated);
}

#[test]
fn empty_branch_evidence_restores_the_checkpoint_unchanged() {
    let checkpoint = checkpoint();
    let branch = ReplayBranch::from_events(checkpoint, Vec::new()).unwrap();
    let evidence = branch.replay_evidence(apply_counter).unwrap();

    assert!(evidence.outcome().is_completed());
    assert_eq!(evidence.source().event_count, 0);
    assert_eq!(evidence.final_state(), &json!({"value": 3}));
}

#[test]
fn semantic_event_hash_excludes_previous_chain_link() {
    let branch = branch_with(7);
    let event = &branch.events()[0];
    let mut changed_link = event.clone();
    changed_link.previous_hash = Some("ab".repeat(32));

    assert_eq!(
        event.semantic_hash().unwrap(),
        changed_link.semantic_hash().unwrap()
    );
    assert_ne!(event.hash, changed_link.calculate_hash().unwrap());
}
