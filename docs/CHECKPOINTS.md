# Checkpoints and replay branches

## Checkpoint document

A checkpoint is one JSON document containing:

| Field | Meaning |
|---|---|
| version | Checkpoint schema version; currently 1. |
| sequence | Event sequence whose resulting state was captured. |
| logical_time | Logical time of that event. |
| event_hash | Hash of the exact event that anchors the snapshot. |
| state | Application-defined JSON state. |
| hash | BLAKE3 digest over all preceding fields. |

The digest input is a fixed-field-order JSON structure containing version, sequence, logical_time, event_hash, and state. The digest field is excluded from its own input.

A checkpoint is created by an application after applying the event it names. ReplayLab can bind the checkpoint to an event and verify its serialized bytes, but it cannot independently prove that the application state is the correct result of that event. That guarantee depends on the producer's capture adapter.

## Creating a checkpoint

The library's ReplayLog checkpoint method accepts an event sequence and a serializable state value. It captures the selected event's sequence, logical time, and event hash.

On restoration against a root log, ReplayLab checks the checkpoint's own digest and confirms that the root log contains the exact event hash and logical time. It then deserializes the state into the caller's chosen type.

Bounded replay uses an inclusive end sequence. An end equal to the checkpoint sequence restores the snapshot without applying more events. An end before the checkpoint or beyond the log is rejected.

## Branch suffix

A branch stores only events after its checkpoint. The checkpoint must be kept with the suffix.

A Recorder created from a checkpoint resumes the global event sequence, logical time, and previous-event hash. New branch events therefore continue the parent event chain without rewriting the root history. Causal parent references may refer to events before the checkpoint or earlier events in the branch.

ReplayBranch validates the checkpoint, suffix sequence, logical-time monotonicity, causal references, first-event anchor, and every event hash before applying the suffix to the checkpoint state.

Two independent recorders created from the same checkpoint produce independent suffixes. They share the same parent anchor but may diverge immediately; neither branch mutates the root log or the other branch.

## Trust and storage

Checkpoint and event hashes are unkeyed BLAKE3 digests. They provide corruption detection, not source authentication. A party who can alter a snapshot can recompute its digest. For trust across machines or security boundaries, sign the checkpoint digest with a trusted identity or persist it in an authenticated append-only store.

The initial implementation does not define a multi-file transaction protocol. Applications should write checkpoint and branch artifacts to temporary files, flush and sync them as required by their durability policy, then publish them together with an atomic manifest or directory rename.
