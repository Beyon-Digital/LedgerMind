# X03 registration — shared-surface needs

Worker lane `temporal` / resource `temporal-reporting`. This lane touched
ONLY its allowed paths (`apps/core/src/finance/temporal/*`,
`apps/core/tests-container/tests/finance_temporal.rs`,
`docs/finance-os/proposals/X03/*`); the items below are the
shared-surface hooks the controller applies at integration.

## 1. Module wiring (controller-owned)

`apps/core/src/finance/mod.rs` — add one line (alphabetical, after
`settlements`, before `workflow`):

```rust
pub mod temporal;
```

(`pub mod finance;` in `apps/core/src/lib.rs` already exists — no lib.rs
change needed.)

Until that line lands, `finance::temporal` is not part of `core_lib`'s
public API. The container suite
(`tests-container/tests/finance_temporal.rs`) `#[path]`-includes the
module's leaf files and declares a `mod finance` shim (`pub use
core_lib::finance::{authorization, commands, context, evidence,
migration, posting, reporting};` plus `pub mod temporal` mapped to the
`#[path]`-included root), so `crate::`/`super::` references inside the
module resolve to the identical concrete types the post-wiring build
sees — the tested bytes are the same.

**Serde-free constraint:** the module deliberately uses no `serde`
derives — `tests-container` has `serde_json` but not `serde` in its
`[dependencies]`, and `tests-container/Cargo.toml` is outside every
lane's allowed paths. Envelope echoes, manifest payloads, and report
rows are hand-encoded via `serde_json::json!`. If wire-level `Serialize`
is wanted at integration, adding `serde` to `tests-container`'s deps
unblocks derives — nothing in the module depends on the absence.

## 2. Tenant migration (controller-owned allocation)

Proposed migration:
`docs/finance-os/proposals/X03/migrations/m2026MMDD_0000ALLOCATE_create_finance_temporal.{rs,sql}`
— the `.sql` is byte-identical to
`apps/core/src/finance/temporal/migrations/tenant.sql` (also
`include_str!`'d by `temporal::ddl::TENANT_DDL`, which is what the
container suite executes).

Controller steps:

1. Allocate the next tenant_template revision id (`next free: 000144`
   observed at branch-off — verify, don't assume).
2. Rename both files to `m<date>_<id>_create_finance_temporal.{rs,sql}`
   under `apps/core/migrations/tenant_template/src/`; update the
   `include_str!` filename to match.
3. Register `mod m<...>;` + the `Migration` impl in
   `tenant_template/src/lib.rs` (controller-owned) and bump
   `docs/finance-os/migrations.json` head + `baseline.json` tenant head.
4. `schema_diff` fold-in: `temporal_snapshot_manifests` (+ its index
   `idx_temporal_manifests_entity`, the trigger function
   `temporal_manifests_append_only`, and the two triggers
   `temporal_manifests_no_update` / `temporal_manifests_no_delete`)
   enters the tenant golden set at that fold — the lane cannot edit the
   golden fixtures.

Creates, in the tenant schema (names unqualified — `search_path`
scoped):

- `temporal_snapshot_manifests` — append-only manifest rows:
  `manifest_id` PK (content-derived), `entity_id` FK →
  `legal_entity_profile`, `report_kind`, `spec_version`, `window_from`
  (NULL = full-history), `accounting_cutoff` (the accounting clock),
  `recorded_at` + `recorded_heads` JSONB `[{book_id, head}]` + an
  informational `pg_snapshot` (the recorded clock), `books`,
  `currencies`, `policy_versions`, `projection_versions`, `coverage`
  JSONB, `content_digest`, `created_by_kind`/`created_by_id`,
  `created_at`; CHECK `report_kind <> ''` and
  `window_from <= accounting_cutoff`.
- `idx_temporal_manifests_entity` on
  `(entity_id, report_kind, created_at DESC)` — the list-manifests
  access path.
- trigger function `temporal_manifests_append_only` + triggers
  `temporal_manifests_no_update` / `temporal_manifests_no_delete`
  enforcing §15.2's immutable-version rule at the storage layer
  (function `CREATE OR REPLACE`, triggers dropped-then-created).

No catalog-side migration is proposed (temporal artifacts are per-tenant
only; the `global_catalog` id `000005` is not needed).

## 3. API surface — what the entrypoints call

`service.rs` exposes one public function per operation. Exactly one
write rides the P06 UoW (`temporal.manifest.capture` →
`command_receipts`/`command_effects`/`command_audit` + the manifest row
in one transaction); every read re-opens the tenant conn inside
`routing::with_tenant_connection`, pins
`SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY` (the C08
`sme::snapshot::pin_read_snapshot` substrate), then
`verify_execution_binding` — the same fence as commands.

| Operation (`receipt.operation`) | Wrapper | Contract |
|---|---|---|
| `temporal.manifest.capture` | `service::capture_snapshot` | `report:export` gate; spec validated fail-closed (kind charset, window order, page limit); content-digest dedupe → `deduplicated` flag + same `manifest_id` |
| `temporal.manifest.get` | `service::get_manifest` | `audit:read`; entity-scoped, absent → `RESOURCE_NOT_FOUND` |
| `temporal.manifest.list` | `service::list_manifests` | `audit:read`; newest-first, optional `report_kind` filter, limit ≤ 200 |
| `temporal.account_activity` | `service::account_activity` | `audit:read`; per `(account_number, currency)` opening/window-debit/window-credit/closing + `head_max`; keyset-paged |
| `temporal.journal_lines` | `service::journal_lines` | `audit:read`; both clocks per row (`accounting_date`, `head_seq`, `posted_at`, journal `created_at`); keyset-paged on `(accounting_date, head_seq, journal_id, ordinal)` |
| `temporal.lineage` | `service::lineage_drilldown` | `audit:read`; figure → journals → receipt/effects → source event → migration disposition → evidence edges → reversal parent + `provenance` verdict |
| `temporal.coverage` | `service::coverage_report` | `audit:read`; retained-history horizon + unresolved-migration counts per book; `COMPLETE`/`PARTIAL_HISTORY` |

Spec-validation behavior: every spec is checked before any read —
`manifest_id`/`cursor`/`book_id` mismatches against the resolved binding
fail `FORBIDDEN` (`book_scope_mismatch`, `cursor_incompatible:*`); a
manifest naming a book outside the caller's scope fails closed.

## 4. Vocabulary + conventions other lanes consume

- **The heads vector is the commit-order authority.** `recorded_heads`
  is `[{"book_id","head"}]` read from `book_heads.head` — `head_seq <=
  head` selects exactly the committed prefix (posting advances `head`
  inside the posting tx under row lock; a rolled-back post consumes no
  number). Never substitute `MAX(sequence)` — lanes joining journal sets
  under a manifest should reuse `report::heads_param`/`HEADS_JOIN`
  semantics (`JOIN jsonb_to_recordset($1::jsonb)`), not re-derive a
  watermark.
- **`types::CursorToken` is the snapshot token.** b64url JSON `{v:1,
  report, filter_fp, entity, manifest, heads, last_key, offset_hint}` ≤
  4096 B. Wrong `report`/`entity`/`filter_fp` → `FORBIDDEN
  cursor_incompatible:*`. The embedded `heads` vector is the paged
  authority — a concurrent backdated posting between pages lands
  strictly `> head` and cannot enter any subsequent page (same manifest
  = same picture).
- **`types::Provenance`** — `POSTED` / `BACKFILLED` / `PARTIAL` /
  `UNKNOWN`. Precedence: a MAPPED/ACCOUNTED `migration_event_map` row
  beats everything; POSTED needs receipt + source event both present;
  one absent → PARTIAL; both absent → UNKNOWN. UNKNOWN is an honest
  boundary, never reconstructed history.
- **`types::SPEC_VERSION = "temporal/v1"`** and
  `manifest::POSTING_PROJECTION_VERSION = "posting/v1"` — the
  `projection_versions` payload pins both.
- **Every row carries both clocks.** Report rows expose
  `accounting_date` + `head_seq` (+ `posted_at`/`created_at` where the
  column exists); the envelope carries `recorded_heads` +
  `accounting_cutoff` + `window_from`. Callers presenting "as of"
  semantics pick the clock by contract — `as accounted for date D`
  filters `accounting_date`, `as known at recorded cutoff T` filters
  `head_seq <= head`.
- **Money** renders only via `render::format_money` (`NUMERIC(28,4)`,
  four fractional digits); timestamps via
  `render::format_utc_isoformat`. No binary float anywhere in the lane.
- **Read-only**: no exported function mutates domain state; capture is
  the single UoW write and writes only `temporal_snapshot_manifests` +
  command-substrate rows.

## 5. What this lane deliberately did NOT do

- No REST/GraphQL entrypoint wiring — controller-owned perimeter; the
  service layer is the integration seam.
- No api-client exports — controller-owned.
- No replay/time-machine claims beyond §15.2's tested-boundary: coverage
  reports retained-history horizons and PARTIAL_HISTORY markers; nothing
  fabricates pre-retention state.
