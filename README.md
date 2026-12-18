# ReplayLab

ReplayLab is an experimental systems-debugging platform for deterministic execution recording, time-travel replay, causal bug analysis, and evidence-driven automated fix verification.

The Rust core provides a versioned event history, tamper-evident hash chains, durable application-state checkpoints, bounded replay, and branchable event suffixes. Applications supply their own deterministic state reducer and decide which external inputs must be recorded.

## Current foundation

- **Versioned event format:** newline-delimited JSON records with explicit sequence numbers and caller-defined logical time.
- **Tamper-evident history:** each event is BLAKE3-hashed and linked to the preceding event.
- **Causal references:** events can name earlier events as parents; forward references, duplicates, and unordered parent lists are rejected.
- **Strict verification:** sequence gaps, time regressions, invalid versions, broken hash links, malformed JSON, and modified payloads fail closed.
- **Durable checkpoints:** application state is serialized with a digest and anchored to the exact event hash and logical time.
- **Bounded replay:** restore a checkpoint and replay through a selected inclusive event sequence.
- **Branching:** continue recording from a checkpoint; branch events retain global sequence numbers and the parent's event-hash chain.
- **CLI and CI:** generate, verify, replay, checkpoint, branch, and validate event histories automatically.

## Quick start

Requires a stable Rust toolchain with Cargo.

Run the tests:

    cargo test --workspace

Create and verify a sample log:

    cargo run -p replaylab-cli -- demo --output demo.rpl
    cargo run -p replaylab-cli -- verify demo.rpl
    cargo run -p replaylab-cli -- replay demo.rpl

Save state after event zero:

    cargo run -p replaylab-cli -- checkpoint demo.rpl --sequence 0 --output counter.chk

Create a branch from that checkpoint:

    cargo run -p replaylab-cli -- branch-demo --checkpoint counter.chk --output experiment.rpl

Replay and verify the branch:

    cargo run -p replaylab-cli -- replay-branch --checkpoint counter.chk experiment.rpl

The checkpoint and branch suffix are separate durable files. Store and transfer them together.

## Event-log invariants

1. Event sequences start at zero and increase by exactly one.
2. Logical time is supplied by the recording application and may stay equal or increase; ReplayLab does not read the wall clock.
3. Causal parent sequence numbers are unique, strictly increasing, and lower than the child event sequence.
4. Every event includes the hash of the previous event, except the first event, whose previous hash is null.
5. The event hash covers the format version, sequence, logical time, kind, parents, payload, and previous hash.
6. A log is validated in full before it is exposed for replay.

## Checkpoint and branch invariants

1. A checkpoint captures application state immediately after one specific event.
2. The checkpoint records that event's sequence, logical time, and hash.
3. Its own digest covers the checkpoint format version, anchor metadata, and serialized state.
4. Restoring from a checkpoint against a root log requires an exact event-hash and logical-time match.
5. A branch suffix starts at the checkpoint sequence plus one and links its first event to the checkpoint's event hash.
6. Branch verification validates every suffix event before replay; an empty suffix is valid and restores the checkpoint state unchanged.
7. Bounded replay end positions are inclusive and cannot precede the checkpoint or exceed the root log.

The snapshot digest is an integrity check, not a signature. It detects accidental state changes but does not authenticate who created the checkpoint. An attacker able to replace the checkpoint and recompute its digest can create a different snapshot. Use signed checkpoints or an external trusted store when provenance is required.

## Security boundary

The event hash chain and checkpoint digest are unkeyed BLAKE3 hashes. They detect accidental corruption and edits that do not also recompute the hashes. They are not signatures, authenticated provenance, or defenses against an attacker who can rewrite all affected data.

Replay determinism depends on the application reducer. Randomness, external observations, environment variables, I/O results, and side effects must be captured as events if a replay is expected to reproduce them. This release does not instrument arbitrary processes or promise transparent whole-program replay.

## Repository layout

- crates/replaylab-core — event model, recorder, verifier, checkpoints, and replay branches.
- crates/replaylab-cli — demonstration, verification, checkpoint, branch, and replay commands.
- docs/FORMAT.md — v1 event record layout and validation rules.
- docs/CHECKPOINTS.md — checkpoint and branch format, lifecycle, and trust model.
- .github/workflows/ci.yml — formatting, Clippy, tests, and release build.

## Roadmap

1. Causal graph queries and event-difference tooling.
2. Checkpoint indexing and faster random access for large logs.
3. Capture adapters for selected runtimes and simulation engines.
4. Signed checkpoints and provenance verification.
5. Evidence bundles for before/after regression verification.

The roadmap is staged behind an auditable event and checkpoint contract.
