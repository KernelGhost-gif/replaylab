use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Event, ReplayBranch, ReplayError, Result};

/// Relationship between two histories sharing the exact same checkpoint.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BranchRelation {
    Identical,
    LeftExtendsRight,
    RightExtendsLeft,
    Diverged,
}

/// An event field whose semantic value differs between two branches.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EventField {
    LogicalTime,
    Kind,
    Parents,
    Payload,
}

/// A self-contained event summary at the first semantic divergence.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct EventSnapshot {
    pub sequence: u64,
    pub logical_time: u64,
    pub kind: String,
    pub parents: Vec<u64>,
    pub payload: Value,
    /// Hash of semantic event content, excluding the preceding chain link.
    pub semantic_hash: String,
    /// Hash including the event's preceding chain link.
    pub chain_hash: String,
}

impl EventSnapshot {
    fn from_event(event: &Event) -> Result<Self> {
        Ok(Self {
            sequence: event.sequence,
            logical_time: event.logical_time,
            kind: event.kind.clone(),
            parents: event.parents.clone(),
            payload: event.payload.clone(),
            semantic_hash: event.semantic_hash()?,
            chain_hash: event.hash.clone(),
        })
    }
}

/// First point at which two branches contain different semantic events.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct EventDivergence {
    pub sequence: u64,
    pub left: EventSnapshot,
    pub right: EventSnapshot,
    pub changed_fields: Vec<EventField>,
    pub chain_hash_changed: bool,
    /// All causal ancestors shared by the two divergent events.
    pub shared_causal_ancestors: Vec<u64>,
    /// Maximal shared ancestors: the nearest shared causal frontier.
    pub shared_causal_frontier: Vec<u64>,
    pub left_only_causal_ancestors: Vec<u64>,
    pub right_only_causal_ancestors: Vec<u64>,
}

/// Result of comparing two branch suffixes with the same checkpoint.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct BranchComparison {
    pub relation: BranchRelation,
    pub checkpoint_sequence: u64,
    pub common_prefix_events: usize,
    pub left_event_count: usize,
    pub right_event_count: usize,
    pub divergence: Option<EventDivergence>,
}

impl ReplayBranch {
    /// Compares two branches anchored to the exact same checkpoint.
    ///
    /// The earliest semantic difference is reported. Hash-chain differences
    /// are recorded separately and are not mistaken for the root semantic cause.
    pub fn compare(&self, other: &Self) -> Result<BranchComparison> {
        if self.checkpoint() != other.checkpoint() {
            return Err(ReplayError::BranchBaseMismatch);
        }

        let left = self.events();
        let right = other.events();
        let shared_len = left.len().min(right.len());
        let mut common_prefix_events = 0;

        while common_prefix_events < shared_len
            && same_semantic_event(&left[common_prefix_events], &right[common_prefix_events])
        {
            common_prefix_events += 1;
        }

        let relation = if common_prefix_events < shared_len {
            BranchRelation::Diverged
        } else if left.len() == right.len() {
            BranchRelation::Identical
        } else if left.len() > right.len() {
            BranchRelation::LeftExtendsRight
        } else {
            BranchRelation::RightExtendsLeft
        };

        let divergence = if relation == BranchRelation::Diverged {
            let left_event = &left[common_prefix_events];
            let right_event = &right[common_prefix_events];
            Some(build_divergence(self, other, left_event, right_event)?)
        } else {
            None
        };

        Ok(BranchComparison {
            relation,
            checkpoint_sequence: self.checkpoint().sequence(),
            common_prefix_events,
            left_event_count: left.len(),
            right_event_count: right.len(),
            divergence,
        })
    }
}

fn same_semantic_event(left: &Event, right: &Event) -> bool {
    left.sequence == right.sequence
        && left.logical_time == right.logical_time
        && left.kind == right.kind
        && left.parents == right.parents
        && left.payload == right.payload
}

fn build_divergence(
    left_branch: &ReplayBranch,
    right_branch: &ReplayBranch,
    left: &Event,
    right: &Event,
) -> Result<EventDivergence> {
    let mut changed_fields = Vec::new();
    if left.logical_time != right.logical_time {
        changed_fields.push(EventField::LogicalTime);
    }
    if left.kind != right.kind {
        changed_fields.push(EventField::Kind);
    }
    if left.parents != right.parents {
        changed_fields.push(EventField::Parents);
    }
    if left.payload != right.payload {
        changed_fields.push(EventField::Payload);
    }

    let left_ancestors = causal_ancestors(left_branch, left);
    let right_ancestors = causal_ancestors(right_branch, right);
    let shared: BTreeSet<u64> = left_ancestors
        .intersection(&right_ancestors)
        .copied()
        .collect();
    let left_only = left_ancestors
        .difference(&right_ancestors)
        .copied()
        .collect();
    let right_only = right_ancestors
        .difference(&left_ancestors)
        .copied()
        .collect();

    let graph = left_branch.causal_graph();
    let mut frontier = Vec::new();
    for candidate in &shared {
        let mut has_shared_descendant = false;
        for other in &shared {
            if candidate != other && graph.is_ancestor(*candidate, *other)? {
                has_shared_descendant = true;
                break;
            }
        }
        if !has_shared_descendant {
            frontier.push(*candidate);
        }
    }

    Ok(EventDivergence {
        sequence: left.sequence,
        left: EventSnapshot::from_event(left)?,
        right: EventSnapshot::from_event(right)?,
        changed_fields,
        chain_hash_changed: left.hash != right.hash,
        shared_causal_ancestors: shared.into_iter().collect(),
        shared_causal_frontier: frontier,
        left_only_causal_ancestors: left_only,
        right_only_causal_ancestors: right_only,
    })
}

fn causal_ancestors(branch: &ReplayBranch, event: &Event) -> BTreeSet<u64> {
    let by_sequence: BTreeMap<u64, &Event> = branch
        .events()
        .iter()
        .map(|item| (item.sequence, item))
        .collect();

    let mut ancestors = BTreeSet::new();
    let mut pending = event.parents.clone();

    while let Some(sequence) = pending.pop() {
        if !ancestors.insert(sequence) {
            continue;
        }
        if let Some(parent) = by_sequence.get(&sequence) {
            pending.extend(parent.parents.iter().copied());
        }
    }

    ancestors
}
