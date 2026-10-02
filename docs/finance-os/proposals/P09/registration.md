# P09 registration — shared-surface needs

Worker lane `evidence` / resource `evidence-kernel`. This lane touched ONLY
its allowed paths (`apps/core/src/finance/evidence/*`,
`apps/core/tests-container/tests/finance_evidence.rs`,
`docs/finance-os/proposals/P09/*`); the items below are the shared-surface
hooks the controller applies at integration.

## 1. Module wiring (controller-owned)

`apps/core/src/finance/mod.rs` — add one line (alphabetical, after
`context`, before `identity`):

```rust
pub mod evidence;
```

(`pub mod finance;` in `apps/core/src/lib.rs` already exists — no lib.rs
change needed.)

Until that line lands, `finance::evidence` is not part of `core_lib`'s
public API. The container suite
(`tests-container/tests/finance_evidence.rs`) `#[path]`-includes the
module's leaf files and declares crate-path shims (`mod db`, `mod errors`,
`mod finance { context, authorization, commands }` re-exporting `core_lib`
items), so `crate::`/`super::` references inside the module resolve to the
identical concrete types the post-wiring build sees — the tested bytes are
the same.

**Serde-free constraint:** the module deliberately uses no `serde` derives —
`tests-container` has `serde_json` but not `serde` in its `[dependencies]`,
and `tests-container/Cargo.toml` is outside every lane's allowed paths.
Envelope payload echoes and receipt `result` payloads are hand-encoded via
`serde_json::json!` (compact id/dedupe projections, not full row dumps).
If the controller later wants wire-level `Serialize` on the outcome types,
adding `serde` to `tests-container`'s deps unblocks derives — do it at
integration if desired; nothing in the module depends on the absence.

## 2. Tenant migration (controller-owned allocation)

Proposed migration:
`docs/finance-os/proposals/P09/migrations/m2026MMDD_0000ALLOCATE_create_evidence_tables.{rs,sql}`
— the `.sql` is byte-identical to
`apps/core/src/finance/evidence/migrations/tenant.sql` (also
`include_str!`'d by `evidence::ddl::TENANT_DDL`, which is what the
container suite executes).

Controller steps:

1. Allocate the next tenant_template revision id (`next free: 000117` per
   dispatch — verify, don't assume).
2. Rename both files to `m<date>_<id>_create_evidence_tables.{rs,sql}`
   under `apps/core/migrations/tenant_template/src/`; update the
   `include_str!` filename to match.
3. Register `mod m<...>;` + the `Migration` impl in
   `tenant_template/src/lib.rs` (controller-owned) and bump
   `docs/finance-os/migrations.json` head + `baseline.json` tenant head.

Creates, in the tenant schema (names unqualified — `search_path` scoped):

- enums `evidence_link_kind` (`SUPPORTING`, `DERIVED_FROM`, `APPROVED_BY`,
  `SUPERSEDES`) and `evidence_link_status` (`ASSERTED`, `VERIFIED`) —
  wrapped in `DO $$ … EXCEPTION WHEN duplicate_object` blocks;
- `evidence_objects` — the write-once anchor row; PK `evidence_id`
  (content-derived), UNIQUE `(entity_id, checksum_sha256, document_type,
  book_id)` (book-pinned identity), payload columns frozen after insert;
- `evidence_versions` — append-only version bytes; PK `version_id`,
  UNIQUE `(evidence_id, version_no)`;
- `evidence_links` — typed provenance edges; PK `link_id` (edge-identity
  derived), identity columns frozen, only the `ASSERTED → VERIFIED`
  transition permitted;
- `extraction_runs` — parser/model output per version; PK `run_id`
  (deterministic), single-shot review columns;
- trigger functions `evidence_objects_write_once`,
  `evidence_versions_append_only`, `evidence_links_append_only`,
  `extraction_runs_write_once` enforcing §9 write-once/append-only at the
  storage layer (functions `CREATE OR REPLACE`, triggers dropped-then-created).

No catalog-side migration is proposed (evidence is per-tenant only; the
`global_catalog` id `000005` is not needed).

## 3. API surface — what the entrypoints call

Writes ride the P06 UoW (`service.rs` exposes one wrapper per op; domain
lanes composing evidence ops inside their own handlers call the tx-level
`objects`/`versions`/`links`/`extraction`/`lifecycle` functions directly on
the in-flight `DatabaseTransaction`):

| Operation (`receipt.operation`) | Wrapper | Contract |
|---|---|---|
| `evidence.register` | `service::record_document` | dedupe on derived identity; `deduplicated` flag on the outcome |
| `evidence.append_version` | `service::append_version` | `MAX(version_no)+1` under parent `FOR UPDATE`; same checksum → dedupe |
| `evidence.link` | `service::assert_link` | edge-identity dedupe; `SUPERSEDES`→evidence only, self/cycle refused |
| `evidence.verify_link` | `service::verify_link` | `ASSERTED→VERIFIED`; re-verify is FORBIDDEN |
| `evidence.set_hold` | `service::set_legal_hold` | `expected_version` optimistic guard → `VERSION_CONFLICT` |
| `evidence.redact` | `service::redact` | version guard first, then hold/already-redacted FORBIDDEN |
| `extraction.record` | `service::record_extraction` | `(version, parser, model, output sig)` dedupe; shape validated |
| `extraction.review` | `service::review_extraction` | one review only; `CORRECTED` requires `corrected_fields` |

Reads (each re-opens the tenant conn + `verify_execution_binding` — same
fence as commands): `get_object`, `list_objects` (keyset), `list_versions`,
`links_for_target` (optional `effect_index` filter), `links_for_evidence`,
`resolve_ref`/`resolve_refs` (safe context refs), `provenance_ancestors`,
`provenance_descendants`, `list_extraction_runs`, `get_extraction_run`,
`deletion_eligibility`.

## 4. Vocabulary + provenance conventions other lanes consume

- `resolver::ContextRef { kind, id, effect_index, version_locator }` is the
  cross-lane "safe reference" type — resolve it through
  `service::resolve_ref` / `resolver::resolve` rather than hand-joining
  finance tables; resolution is scope-checked and never leaks existence.
- `TargetKind::CommandEffect` addressing: `target_id` = the parent
  `command_receipts.command_id`, `effect_index` = `command_effects.ordinal`
  (effects have no uuid). `service::links_for_target` scope-checks the
  receipt when the kind is `COMMAND_EFFECT`.
- `digest::{evidence_identity, version_identity, link_identity,
  run_identity}` are the deterministic id derivations other lanes must use
  (never fresh `Uuid::new_v4()` for persisted ids).
- `types::LinkKind::{Supporting, DerivedFrom, ApprovedBy, Supersedes}` and
  `TargetKind::{CommandReceipt, CommandEffect, JournalEntry, MediaObject,
  EvidenceObject}` are the §9.4 vocab — extend by enum addition, not raw
  strings.
