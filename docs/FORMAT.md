# ReplayLab event format v1

ReplayLab v1 stores one JSON object per line. A file is a sequence of complete records; blank lines are invalid. A final record without a terminating newline is accepted only when it is otherwise complete JSON.

## Record fields

| Field | Type | Meaning |
|---|---|---|
| version | unsigned integer | Must equal 1. |
| sequence | unsigned integer | Zero-based contiguous event number. |
| logical_time | unsigned integer | Producer-defined monotonic logical time. |
| kind | string | Non-empty event category, at most 128 UTF-8 bytes, no control characters. |
| parents | array of unsigned integers | Unique, strictly increasing references to earlier event sequences. |
| payload | JSON value | Producer-defined event data. |
| previous_hash | string or null | Hash of the prior event, null only for sequence zero. |
| hash | lowercase hexadecimal string | BLAKE3 digest of the hash material. |

## Hash construction

The hash input is the UTF-8 byte representation of a JSON object with these fields in this order:

1. version
2. sequence
3. logical_time
4. kind
5. parents
6. payload
7. previous_hash

The hash field itself is excluded. Serialization uses serde_json's default behavior, including its default object-key ordering for payload objects. The BLAKE3 digest is encoded as 64 lowercase hexadecimal characters.

For event zero, previous_hash is JSON null. Each subsequent event includes the exact previous event hash. A verifier checks the complete sequence and link chain before exposing a ReplayLog.

## Validation behavior

A verifier rejects unsupported versions, sequence gaps or reordering, decreasing logical time, empty records, malformed JSON, invalid causal parents, incorrect previous hashes, and incorrect event hashes. It does not skip bad records or attempt automatic repair.

The hash chain is tamper-evident, not authenticated. Anyone able to replace the entire log can recompute the chain. Applications requiring provenance must add signatures or trusted checkpoints outside this v1 format.
