# X03 contract impact — temporal report snapshots + source lineage

## Perimeter changes

**None in this lane.** The lane adds only the service layer under
`finance::temporal`; no REST/GraphQL route, no api-client export, no
graph schema change (all controller-owned surfaces — see
`registration.md`). When the controller wires entrypoints, the additive
contract surface is:

## New read operations (additive only)

All reads are `audit:read`-capability-gated, entity/book-scope-checked,
and executed under `REPEATABLE READ, READ ONLY` + execution-binding
verification:

- `temporal.manifest.get` / `temporal.manifest.list`
- `temporal.account_activity` — `(account, currency)` opening / window
  totals / closing under both clocks, keyset-paged
- `temporal.journal_lines` — raw two-clock journal-line feed,
  keyset-paged
- `temporal.lineage` — figure → source drilldown with `provenance`
  verdict (`POSTED`/`BACKFILLED`/`PARTIAL`/`UNKNOWN`)
- `temporal.coverage` — retained-history horizon + unresolved-source
  counts per book

## New write operation (one, additive)

- `temporal.manifest.capture` — `report:export`-capability-gated; rides
  the P06 UoW (receipt + effect `manifest:{id}` + audit) and inserts the
  immutable `temporal_snapshot_manifests` row. Idempotent by content
  identity: identical facts dedupe to the same `manifest_id` with
  `deduplicated: true`.

## New table (additive only)

- `temporal_snapshot_manifests` (tenant schema) + DESC index + two
  append-only triggers. No existing table altered; no existing row
  touched. Manifests are read-side artifacts — not a mutation path into
  domain state.

## Wire contract notes (handoff §17 conformance)

- **Pagination**: `page.next_cursor` opaque b64url ≤ 4096 B; the token
  carries the recorded `heads` vector + `manifest_id` provenance +
  `filter_fp`; wrong report/entity/filter → `FORBIDDEN`, never silent
  drift.
- **Cutoff metadata on every response**: `window_from`,
  `accounting_cutoff`, `recorded_heads`, `recorded_at`, `manifest_id`,
  `coverage`, `spec_version`, `report` — the two clocks travel together.
- **Money/timestamps**: `Monetary_String`/`NUMERIC(28,4)` via
  `render::format_money`; `+00:00` isoformat via
  `render::format_utc_isoformat`.
- **Error vocabulary**: `FORBIDDEN`, `RESOURCE_NOT_FOUND`,
  `RETRYABLE_CONFLICT`, `DEPENDENCY_UNAVAILABLE` — the shared
  `finance::context::error` vocab constants.
- **Honest absence**: missing journals/lines/migration rows come back as
  `{present: false}` markers and `UNKNOWN` provenance — never
  reconstructed history, per §15.2.

## No impact on existing contracts

No golden fixture changes, no existing operation renamed or re-shaped,
no enum/member additions to shared vocabularies.
