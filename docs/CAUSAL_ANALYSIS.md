# Causal analysis, branch comparison, and replay evidence

ReplayLab derives causal metadata from the parent sequence numbers already recorded in each event. It does not infer dependencies from payload text or wall-clock timestamps.

## Causal graph

A causal graph is a directed acyclic graph with edges oriented from parent event to dependent event. Event sequence numbers are strictly increasing, and every parent must refer to an earlier sequence, so cycles are rejected by construction.

The graph API exposes direct edges, nodes, roots, and node metadata; transitive ancestors and descendants; ancestor checks; and a deterministic shortest path from a cause to a dependent event.

For a full ReplayLog, every referenced event is present. For a branch suffix, the checkpoint is included as an anchor. Any parent referenced before the checkpoint but not present in the suffix is represented as an external-reference node. Such a node proves that a dependency was named, but its earlier dependencies cannot be expanded without the root log.

## Branch comparison

Two branches can be compared only when their complete checkpoints match, including the captured state. Matching an event hash alone is insufficient: the same event anchor with different snapshot state would produce different continuation behavior.

Comparison scans events in sequence order and finds the first semantic event mismatch. Semantic content includes format version, sequence, logical time, kind, causal parents, and payload. The previous-event hash is excluded from semantic comparison because a real difference changes the hash chain of every later event.

The report classifies branches as follows:

- identical: same semantic suffix and same length.
- left extends right: the right suffix is an exact semantic prefix of the left.
- right extends left: the left suffix is an exact semantic prefix of the right.
- diverged: both contain an event at the first mismatching sequence.

For a divergence, ReplayLab returns both event snapshots, the changed semantic fields, semantic and chain hashes, and causal ancestry context. The shared causal frontier contains shared ancestors that are not themselves ancestors of another shared ancestor. This identifies the nearest shared causal context; it is evidence for investigation, not proof that one of those events is the root cause.

## Replay evidence

A replay evidence document records whether the source is a root log or branch; the checkpoint anchor when the source is a branch; the event range, count, and terminal event hash; whether the deterministic reducer completed or failed, including the failing event and error text; the serialized final state or partial state after a failed reducer call; and a digest of the state and a digest covering the complete evidence document.

Evidence comparison reports source equality, outcome equality, state equality, and changed JSON Pointer paths. The list is capped at 256 paths to bound report size; changed_paths_truncated indicates that more differences exist.

A reducer may mutate state before returning an error. The evidence therefore records that partial state alongside a failed outcome and must not be mistaken for a completed replay.

## Trust model and limits

Event, checkpoint, and replay-evidence digests use unkeyed BLAKE3. They provide corruption detection when an attacker cannot also rewrite and recompute all affected digests. They do not authenticate authorship or provide non-repudiation.

A replay comparison can explain recorded semantic differences and show causal relationships explicitly present in the event stream. It cannot infer unrecorded external inputs, prove a reducer is deterministic, or establish a real-world root cause without application-specific instrumentation and domain knowledge.

For defensible regression evidence, preserve the original logs, checkpoints, evidence documents, reducer version, and the exact application build used for each replay. Sign evidence digests or store them in an authenticated append-only system when provenance matters.
