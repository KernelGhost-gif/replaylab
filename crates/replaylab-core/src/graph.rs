use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::{Checkpoint, Event, ReplayError, Result};

/// One event or ancestry anchor in a causal dependency graph.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct CausalNode {
    /// Global event sequence, or an earlier referenced sequence whose event
    /// is outside the available branch suffix.
    pub sequence: u64,
    /// Event kind when the complete event is available.
    pub kind: Option<String>,
    /// Logical time when the complete event or checkpoint anchor is available.
    pub logical_time: Option<u64>,
    /// Direct causal parents, ordered by sequence.
    pub parents: Vec<u64>,
    /// True for the checkpoint that anchors a branch graph.
    pub checkpoint_anchor: bool,
    /// True when the branch suffix references an event not included in the graph.
    pub external_reference: bool,
}

/// A directed causal edge from an earlier parent to a later child.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct CausalEdge {
    pub parent_sequence: u64,
    pub child_sequence: u64,
}

/// A deterministic, queryable view of event parent relationships.
///
/// Edges are oriented from cause/dependency to dependent event. The graph is
/// derived metadata; it never changes or reorders the underlying event log.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CausalGraph {
    nodes: BTreeMap<u64, CausalNode>,
}

impl CausalGraph {
    pub(crate) fn from_log_events(events: &[Event]) -> Self {
        Self::from_known_events(events, None)
    }

    pub(crate) fn from_branch_events(checkpoint: &Checkpoint, events: &[Event]) -> Self {
        Self::from_known_events(events, Some(checkpoint))
    }

    fn from_known_events(events: &[Event], checkpoint: Option<&Checkpoint>) -> Self {
        let mut nodes = BTreeMap::new();

        if let Some(checkpoint) = checkpoint {
            nodes.insert(
                checkpoint.sequence(),
                CausalNode {
                    sequence: checkpoint.sequence(),
                    kind: None,
                    logical_time: Some(checkpoint.logical_time()),
                    parents: Vec::new(),
                    checkpoint_anchor: true,
                    external_reference: false,
                },
            );
        }

        for event in events {
            nodes.insert(
                event.sequence,
                CausalNode {
                    sequence: event.sequence,
                    kind: Some(event.kind.clone()),
                    logical_time: Some(event.logical_time),
                    parents: event.parents.clone(),
                    checkpoint_anchor: false,
                    external_reference: false,
                },
            );
        }

        let referenced: BTreeSet<u64> = nodes
            .values()
            .flat_map(|node| node.parents.iter().copied())
            .collect();

        for sequence in referenced {
            nodes.entry(sequence).or_insert_with(|| CausalNode {
                sequence,
                kind: None,
                logical_time: None,
                parents: Vec::new(),
                checkpoint_anchor: false,
                external_reference: true,
            });
        }

        Self { nodes }
    }

    /// Returns graph nodes in ascending sequence order.
    pub fn nodes(&self) -> impl Iterator<Item = &CausalNode> {
        self.nodes.values()
    }

    /// Returns the node for one sequence, if it is represented in this graph.
    pub fn node(&self, sequence: u64) -> Option<&CausalNode> {
        self.nodes.get(&sequence)
    }

    /// Returns the number of represented nodes, including external references.
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Returns the number of direct causal edges.
    pub fn edge_count(&self) -> usize {
        self.nodes.values().map(|node| node.parents.len()).sum()
    }

    /// Returns all direct edges in deterministic sequence order.
    pub fn edges(&self) -> Vec<CausalEdge> {
        let mut edges = Vec::with_capacity(self.edge_count());
        for node in self.nodes.values() {
            for parent_sequence in &node.parents {
                edges.push(CausalEdge {
                    parent_sequence: *parent_sequence,
                    child_sequence: node.sequence,
                });
            }
        }
        edges.sort_unstable();
        edges
    }

    /// Returns nodes with no known direct parents.
    ///
    /// This includes external-reference placeholders and the checkpoint anchor.
    pub fn roots(&self) -> Vec<u64> {
        self.nodes
            .values()
            .filter(|node| node.parents.is_empty())
            .map(|node| node.sequence)
            .collect()
    }

    /// Returns every transitive parent of an event, sorted by sequence.
    pub fn ancestors_of(&self, sequence: u64) -> Result<Vec<u64>> {
        let node = self
            .nodes
            .get(&sequence)
            .ok_or(ReplayError::UnknownCausalNode { sequence })?;

        let mut visited = BTreeSet::new();
        let mut pending = node.parents.clone();

        while let Some(parent) = pending.pop() {
            if !visited.insert(parent) {
                continue;
            }
            if let Some(parent_node) = self.nodes.get(&parent) {
                pending.extend(parent_node.parents.iter().copied());
            }
        }

        Ok(visited.into_iter().collect())
    }

    /// Returns every transitive dependent of a node, sorted by sequence.
    pub fn descendants_of(&self, sequence: u64) -> Result<Vec<u64>> {
        if !self.nodes.contains_key(&sequence) {
            return Err(ReplayError::UnknownCausalNode { sequence });
        }

        let mut children: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for node in self.nodes.values() {
            for parent in &node.parents {
                children.entry(*parent).or_default().push(node.sequence);
            }
        }

        let mut visited = BTreeSet::new();
        let mut pending = children.get(&sequence).cloned().unwrap_or_default();

        while let Some(child) = pending.pop() {
            if !visited.insert(child) {
                continue;
            }
            if let Some(next) = children.get(&child) {
                pending.extend(next.iter().copied());
            }
        }

        Ok(visited.into_iter().collect())
    }

    /// Returns true when ancestor is a transitive causal parent of descendant.
    pub fn is_ancestor(&self, ancestor: u64, descendant: u64) -> Result<bool> {
        if !self.nodes.contains_key(&ancestor) {
            return Err(ReplayError::UnknownCausalNode { sequence: ancestor });
        }
        Ok(self
            .ancestors_of(descendant)?
            .binary_search(&ancestor)
            .is_ok())
    }

    /// Returns a shortest directed path from an ancestor to a descendant.
    ///
    /// The returned path includes both endpoints. Returns None when the
    /// nodes exist but are not causally connected.
    pub fn shortest_path(&self, from: u64, to: u64) -> Result<Option<Vec<u64>>> {
        if !self.nodes.contains_key(&from) {
            return Err(ReplayError::UnknownCausalNode { sequence: from });
        }
        if !self.nodes.contains_key(&to) {
            return Err(ReplayError::UnknownCausalNode { sequence: to });
        }
        if from == to {
            return Ok(Some(vec![from]));
        }

        let mut children: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for node in self.nodes.values() {
            for parent in &node.parents {
                children.entry(*parent).or_default().push(node.sequence);
            }
        }
        for values in children.values_mut() {
            values.sort_unstable();
        }

        let mut queue = VecDeque::from([from]);
        let mut previous = BTreeMap::<u64, u64>::new();
        let mut visited = BTreeSet::from([from]);

        while let Some(current) = queue.pop_front() {
            if let Some(next_nodes) = children.get(&current) {
                for next in next_nodes {
                    if !visited.insert(*next) {
                        continue;
                    }
                    previous.insert(*next, current);
                    if *next == to {
                        let mut path = vec![to];
                        let mut cursor = to;
                        while let Some(parent) = previous.get(&cursor) {
                            path.push(*parent);
                            cursor = *parent;
                        }
                        path.reverse();
                        return Ok(Some(path));
                    }
                    queue.push_back(*next);
                }
            }
        }

        Ok(None)
    }
}
