# ReplayLab

ReplayLab is an experimental systems-debugging platform for deterministic execution recording, time-travel replay, causal bug analysis, and evidence-driven regression verification.

The Rust core provides a versioned event history, tamper-evident hash chains, durable application-state checkpoints, bounded replay, branchable event suffixes, causal graph queries, first-divergence analysis, and integrity-checked replay evidence. Applications supply their own deterministic state reducer and decide which external inputs must be recorded.

## Current foundation

- **Versioned event format:** newline-delimited JSON records with explicit sequence numbers and caller-defined logical time.
- **Tamper-evident history:** each event is BLAKE3-hashed and linked to the preceding event.
- **Causal references:** events can name earlier events as parents; forward references, duplicates, and unordered parent lists are rejected.
- **Strict verification:** sequence gaps, time regressions, invalid versions, broken hash links, malformed JSON, and modified payloads fail closed.
- **Durable checkpoints:** application state is serialized with a digest and anchored to the exact event hash and logical time.
- **Bounded replay:** restore a checkpoint and replay through a selected inclusive event sequence.
- **Branching:** continue recording from a checkpoint; branch events retain global sequence numbers and the parent's event-hash chain.
- **Causal graph:** inspect dependency edges, roots, ancestors, descendants, and shortest causal paths.
- **Branch diff:** find the earliest semantic divergence and inspect changed fields and the nearest shared causal frontier.
- **Replay evidence:** capture final or failed partial state, compare before/after outcomes, and report changed JSON Pointer paths.
- **CLI and CI:** generate, verify, replay, checkpoint, branch, analyze, and validate histories automatically.

## Quick start

Requires a stable Rust toolchain with Cargo.

Run the tests:

    cargo test --workspace

Create and verify a sample log:

    cargo run -p replaylab-cli -- demo --output demo.rpl
    cargo run -p replaylab-cli -- verify demo.rpl
    cargo run -p replaylab-cli -- replay demo.rpl

Inspect causal dependencies:

    cargo run -p replaylab-cli -- graph demo.rpl --sequence 1

Save state after event zero:

    cargo run -p replaylab-cli -- checkpoint demo.rpl --sequence 0 --output counter.chk

Create two independent branches from that checkpoint:

    cargo run -p replaylab-cli -- branch-demo --checkpoint counter.chk --amount 7 --output experiment-a.rpl
    cargo run -p replaylab-cli -- branch-demo --checkpoint counter.chk --amount 9 --output experiment-b.rpl

Find the earliest semantic divergence:

    cargo run -p replaylab-cli -- diff-branches --checkpoint counter.chk experiment-a.rpl experiment-b.rpl

Capture and compare replay evidence:

    cargo run -p replaylab-cli -- branch-evidence --checkpoint counter.chk experiment-a.rpl --output before.json
    cargo run -p replaylab-cli -- branch-evidence --checkpoint counter.chk experiment-b.rpl --output after.json
    cargo run -p replaylab-cli -- compare-evidence before.json after.json

The checkpoint must accompany each branch suffix. Branches being compared must use the exact same checkpoint, including snapshot state.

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
6. Branch verification validates the checkpoint, suffix sequence, logical-time monotonicity, causal references, first-event anchor, and every event hash before replay.
7. Bounded replay end positions are inclusive and cannot precede the checkpoint or exceed the root log.

## Analysis invariants

1. Causal edges point from earlier parent events to later dependent events.
2. Full-log graphs contain all referenced events; branch graphs mark earlier unavailable parents as external references.
3. Branch comparison requires exact checkpoint equality, including application snapshot state.
4. The first divergence compares semantic event content; chain-hash propagation is reported separately.
5. The shared causal frontier is the nearest shared ancestor set, not an automatic proof of root cause.
6. Replay evidence binds source metadata, outcome, final or partial state, and both state and evidence digests.
7. Evidence JSON-path reports are capped at 256 changed paths and explicitly indicate truncation.

## Security boundary

The event hash chain, checkpoint digest, and replay-evidence digest are unkeyed BLAKE3 hashes. They detect accidental corruption and edits that do not also recompute the hashes. They are not signatures, authenticated provenance, or defenses against an attacker who can rewrite all affected data.

Replay determinism depends on the application reducer. Randomness, external observations, environment variables, I/O results, and side effects must be captured as events if a replay is expected to reproduce them. A failed reducer may mutate state before returning an error; evidence records that partial state with a failed outcome.

ReplayLab does not instrument arbitrary processes or promise transparent whole-program replay. Causal analysis can only reason about dependencies explicitly recorded by the producer.

## Repository layout

- crates/replaylab-core — event model, recorder, verifier, checkpoints, replay branches, causal graph, diff, and evidence APIs.
- crates/replaylab-cli — demonstration, verification, checkpoint, branch, graph, diff, and evidence commands.
- docs/FORMAT.md — v1 event record layout and validation rules.
- docs/CHECKPOINTS.md — checkpoint and branch format, lifecycle, and trust model.
- docs/CAUSAL_ANALYSIS.md — graph, divergence, evidence, and analysis limits.
- .github/workflows/ci.yml — formatting, Clippy, tests, end-to-end CLI checks, and release build.

## Roadmap

1. Checkpoint indexing and faster random access for large logs.
2. Signed checkpoints and provenance verification.
3. Capture adapters for selected runtimes and simulation engines.
4. Evidence bundles with reducer/build identity and reproducible manifests.
5. Interactive timeline and causal graph visualization.

The roadmap is staged behind an auditable event, checkpoint, and analysis contract.
