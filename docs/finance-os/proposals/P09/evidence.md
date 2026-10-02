# P09 evidence — evidence objects, provenance links, safe context references

Worker lane `evidence` / resource `evidence-kernel` / branch
`devin/p09-evidence` off `finance-os/integration`.

## Gates run (from `apps/core`, `CARGO_INCREMENTAL=0`, one cargo process at a time)

| Command | Result |
|---|---|
| `cargo test` (default suite) | **160 passed / 0 failed / 0 ignored** (125 lib + 25 `finance_context_values` + 5 `finance_properties` + 2 `golden_parity` + 3 `workspaces`) |
| `cargo test --manifest-path tests-container/Cargo.toml` | **126 passed / 0 failed / 0 ignored** — every suite incl. `schema_diff`, `reads`, `perf_bench`, `db_routing` |
| `cargo clippy --all-targets -- -D warnings` | clean (0 warnings in-workspace) |
| `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | clean (0 warnings in-workspace) |

`tests-container` breakdown: `finance_runs`/`commands_integration` 1+1,
`contacts` 1, `copilot_evals` 1, `copilot_integration` 3, `copilot_runs`
27, `db_routing` 1, `finance_authorization` 14, `finance_commands` 21,
`finance_context` 7, **`finance_evidence` 20**, harness
`faults`/`fixtures`/`gate`/`race`/`replay` 3+3+2+3+2, `finance_identity` 5,
`finance_identity_provisioning` 7, `perf_bench` 1, `reads` 2,
`schema_diff` 1, `vault` 1. No suite skipped (Docker present; `docker
info` OK).

## What the suite proves (all on real Postgres via the P02 harness)

`tests-container/tests/finance_evidence.rs` — 16 `#[tokio::test]`
integration cases + 4 digest unit tests `#[path]`-included from the
module. Table contents are asserted through SQL, not mocks.

- **§9.3 deterministic ids + per-scope dedupe**: `evidence_id` derives
  from `(entity, checksum, document_type, book)`; re-recording identical
  bytes returns the same id with `deduplicated` and inserts no second
  object/version row; different bytes → different id; same bytes under a
  different book pin → different id; same bytes in a different tenant →
  different id. `sha256` digest length-prefixing blocks boundary
  collisions (unit test).
- **Input/vault validation**: malformed checksum → FORBIDDEN; a media
  pointer to a missing row → RESOURCE_NOT_FOUND; locator/checksum
  mismatch against a real `media_objects` row → FORBIDDEN; book pin to
  another entity's book → RESOURCE_NOT_FOUND (fail-closed, no oracle).
- **§9.4 write-once payloads**: `UPDATE` on payload columns → trigger
  rejection; `DELETE` → trigger rejection; `redacted_at` only ever moves
  forward (terminal tombstone); `row_version` must increment by exactly 1.
- **Append-only versions**: `version_no` allocates `MAX+1` under parent
  `FOR UPDATE`; same checksum re-append dedupes to the latest version;
  UPDATE/DELETE on `evidence_versions` rejected by trigger.
- **Typed append-only edges**: all four `LinkKind`s land; identity-column
  UPDATE and DELETE on `evidence_links` rejected; `ASSERTED→VERIFIED`
  works exactly once (second verify → FORBIDDEN).
- **`COMMAND_EFFECT` ordinals**: effect targets address
  `command_effects.ordinal` via `detail.effect_index`; a `CommandEffect`
  ref without `effect_index` is refused at the boundary; with the ordinal
  the edge lands and resolves.
- **§9.5 fail-closed cross-scope refs without leak**: a fabricated
  `command_receipts` row pinned to a *foreign entity* resolves to exactly
  the same `RESOURCE_NOT_FOUND` as a never-existing id — missing vs
  out-of-scope are indistinguishable (the P06 "no oracle" rule), proven
  both for single `resolve` and batched `resolve_refs`.
- **Book-bound contexts**: a book-bound principal sees entity-wide +
  own-book rows, but a SECONDARY book's objects resolve to
  RESOURCE_NOT_FOUND and link/list calls on them fail closed.
- **Supersedes**: chains (`v2 supersedes v1`) land and no mutation touches
  the prior row; self-supersession, cycles (checked via bounded BFS on
  `SUPERSEDES`/`DERIVED_FROM` before insert), and SUPERSEDES onto
  non-evidence targets are all refused FORBIDDEN.
- **Extraction**: dedupe on `(version, parser sig, output sig)`;
  `requires_confirmation()` for low-confidence/model runs; one review
  only — `CORRECTED` requires `corrected_fields`, `CONFIRMED`/`REJECTED`
  forbid them, re-review → FORBIDDEN, original `extracted_fields`
  preserved byte-identically.
- **Provenance**: `ancestors(receipt)` walks `SUPPORTING` edge → evidence,
  then `SUPERSEDES` chain to the earlier object; `descendants(evidence)`
  reveals the superseding edge plus the resolved receipt ref; hops
  out-of-scope end the branch quietly; depth/node caps enforced.
- **Keyset pagination**: `(created_at, id)` keyset with the extra row
  consumed as lookahead — three pages over 5 objects, no dupes, DESC
  order, exhaustion; malformed cursor → `RETRYABLE_CONFLICT` (never
  silently restarts); `document_type` filter composes with pagination.
- **Lifecycle**: `set_legal_hold` guarded by `expected_version` (stale →
  `VERSION_CONFLICT`); hold blocks redact; release → redact lands the
  tombstone; redacted objects withhold `retrieval_handle` on resolve;
  `deletion_eligibility` reports `legal_hold`/`retention_class:X`/
  `linked_edges` dispositions; there is no delete API.
- **UoW integration**: `evidence.register` runs inside `uow::execute` —
  receipt carries `operation='evidence.register'`, `EVIDENCE_OBJECT` +
  `EVIDENCE_VERSION` effects, principal/entity binding; same idempotency
  key replays `Execution::Replay` with no second object; the issued
  receipt itself is a valid `COMMAND_RECEIPT` provenance target
  (`resolve_ref` round-trip).
- **Concurrency**: two commands racing to record identical content with
  distinct idempotency keys (RaceGate-released) commit at least once and
  the identity UNIQUE dedupes to exactly one object row — the loser maps
  to `RETRYABLE_CONFLICT`, never a phantom second row.
- **Silo tenant**: the same kernel + DDL runs identically against a
  dedicated-schema (silo) tenant — `map_existing_tenant`, per-silo DDL
  apply, record/dedupe/resolve all pass on the silo connection.

## Conformance notes

- Every persisted id is derived (`digest.rs` length-prefixed sha256 →
  UUIDv8-style); no `Uuid::new_v4()` is stored by the kernel.
- Payloads/receipts carry `serde_json::json!`-encoded compact projections
  (see registration.md §1 for the serde-free rationale — the
  `tests-container` crate lacks a `serde` dep and its manifest is outside
  allowed paths).
