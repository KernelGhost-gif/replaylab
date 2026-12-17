# ReplayLab

ReplayLab is an experimental systems-debugging platform for deterministic execution recording, time-travel replay, causal bug analysis, and evidence-driven automated fix verification.

This repository starts with a small, auditable Rust core. The first milestone is deliberately narrow: produce a verifiable event history, reject malformed or tampered histories, and replay validated events through a caller-supplied deterministic reducer.

## Current foundation

- **Versioned event format:** newline-delimited JSON records with explicit sequence numbers and caller-defined logical time.
- **Tamper-evident history:** each event is BLAKE3-hashed and linked to the preceding event.
- **Causal references:** an event can name earlier events as parents; forward references, duplicates, and unordered parent lists are rejected.
- **Strict verification:** sequence gaps, time regressions, invalid versions, broken hash links, malformed JSON, and modified payloads fail closed.
- **Deterministic replay API:** verified events are applied in order to a caller-owned state reducer.
- **CLI and CI:** generate a demonstration log, verify it, replay it, and run formatting, lint, test, and release-build checks.

## Quick start

Requires a stable Rust toolchain with Cargo.

    cargo test --workspace

Create a sample log:

    cargo run -p replaylab-cli -- demo --output demo.rpl

Verify its structure and hash chain:

    cargo run -p replaylab-cli -- verify demo.rpl

Replay the demonstration counter:

    cargo run -p replaylab-cli -- replay demo.rpl

## Event-log invariants

1. Event sequences start at zero and increase by exactly one.
2. Logical time is supplied by the recording application and may stay equal or increase; ReplayLab does not read the wall clock.
3. Causal parent sequence numbers are unique, strictly increasing, and lower than the child event sequence.
4. Every event includes the hash of the previous event, except the first event, whose previous hash is null.
5. The event hash covers the format version, sequence, logical time, kind, parents, payload, and previous hash.
6. A log is validated in full before it is exposed for replay.

The v1 hash input is the UTF-8 JSON serialization of a fixed-field-order structure produced by serde_json with its default map ordering. The format version makes future serialization changes explicit rather than silently changing the interpretation of old logs.

## Security boundary

The hash chain detects accidental corruption and edits that do not also recompute the chain. It is **not** a signature, authenticated provenance mechanism, or defense against an attacker who can rewrite the entire log and recompute every hash. Signed checkpoints and trusted capture identities are future work.

Replay determinism also depends on the caller: reducers must be deterministic, and external observations, randomness, environment inputs, and side effects must be recorded as events before a replay can reproduce them. This initial release does not instrument processes, record operating-system state, or promise transparent whole-program replay.

## Repository layout

- crates/replaylab-core — event model, recorder, verifier, and replay API.
- crates/replaylab-cli — demonstration, verification, and replay commands.
- docs/FORMAT.md — v1 record layout and validation rules.
- .github/workflows/ci.yml — formatting, Clippy, tests, and release build.

## Near-term roadmap

1. Durable checkpoints and bounded seek/replay.
2. Snapshot-assisted restoration and deterministic branching.
3. Causal graph queries and event-difference tooling.
4. Capture adapters for selected runtimes and simulation engines.
5. Evidence bundles for before/after regression verification.

The roadmap is intentionally staged behind a trustworthy event format and replay contract.
