# P11 registration — shared-surface needs

Worker lane `migration-controller` / resource `migration-controller`. This
lane touched ONLY its allowed paths
(`apps/core/src/finance/migration/*`,
`apps/core/tests-container/tests/finance_migration.rs`,
`docs/finance-os/rollout/*`); the items below are the shared-surface
hooks the controller applies at integration.

## 1. Module wiring (controller-owned)

`apps/core/src/finance/mod.rs` — add one line (alphabetical, between
`jobs` and `posting`):

```rust
pub mod migration;
```

Current file content is
`pub mod authorization|commands|context|evidence|identity|jobs|posting|workflow;`
— `migration` sorts between `jobs` and `posting`.

(`pub mod finance;` in `apps/core/src/lib.rs` already exists — no lib.rs
change needed.)

Until that line lands, `finance::migration` is not part of `core_lib`'s
public API. The container suite
(`tests-container/tests/finance_migration.rs`) `#[path]`-includes the
module's leaf files as test-root modules and declares crate-path shims
(`mod db`, `mod errors`, `mod finance { context, authorization, commands,
jobs, evidence, posting, workflow }` re-exporting `core_lib` items), so
`crate::`/`super::` references inside the module resolve to the
identical concrete types the post-wiring build sees — the tested bytes
are the same.

**Serde-free constraint:** like P08–P10, the module deliberately uses no
`serde` derives — `tests-container` has `serde_json` but not `serde` in
its `[dependencies]` (controller-owned). Receipt `result` payloads are
hand-encoded via `serde_json::json!`.

## 2. Tenant migration (controller-owned allocation)

Proposed migration pair:
`docs/finance-os/rollout/P11/migrations/m20261002_0000ALLOCATE_create_migration_tables.{rs,sql}`
— the `.sql` is byte-identical to
`apps/core/src/finance/migration/migrations/tenant.sql` (also
`include_str!`'d by `migration::ddl::TENANT_DDL`, which is what the
container suite executes).

Controller steps:

1. Allocate the next tenant_template revision id (`next free: 000121`
   per dispatch — verify, don't assume).
2. Rename both files to `m<date>_<id>_create_migration_tables.{rs,sql}`
   under `apps/core/migrations/tenant_template/src/`; update the
   `include_str!` filename to match.
3. Register `mod m<...>;` + the `Migration` impl in
   `tenant_template/src/lib.rs` (controller-owned) and bump
   `docs/finance-os/migrations.json` head + `baseline.json` tenant head.

Creates, in the tenant schema (names unqualified — `search_path`
scoped):

- `migration_operations` — the durable per-tenant operation ledger
  (P03 resume pattern: `state` + `resume_state` + `completed_steps` +
  `driver_epoch` + `version`; `UNIQUE(entity_id, kind, migration_key)`
  is the idempotent re-open key);
- `migration_event_map` — one row per retained source event with its
  disposition (`MAPPED`/`ACCOUNTED`/`UNSUPPORTED`/`NEEDS_REVIEW`) and
  deterministic `journal_id`; `UNIQUE`-by-PK claim that makes an
  interrupted batch leave zero duplicated postings;
- `migration_parity_reports` — the §18.1.5 gate record
  (`UNIQUE(operation_id, seq)`; `state` PASS/FAIL + `checks` JSONB +
  source/projection stream digests + `evidence_id` cite);
- two additive column widens: `command_receipts.principal_kind` and
  `command_audit_events.principal_kind` `VARCHAR(16) → VARCHAR(24)`.
  The §18.2 replay principal's kind is `SERVICE_PRINCIPAL` (17 chars),
  which the P06 columns cannot hold; the catalog's
  `authorization_claims.principal_kind` already uses `VARCHAR(24)`. The
  widen is purely additive — no table rewrite, no data change, safe to
  re-run.

All DDL is idempotent (`CREATE TABLE/INDEX IF NOT EXISTS`; `ALTER COLUMN
TYPE` is re-run-safe because the target width is reached
unconditionally). No `CREATE INDEX CONCURRENTLY` (§18.3).

No catalog-side migration is proposed (the operator is per-tenant only;
the `global_catalog` id `000005` is not needed).

## 3. Command vocabulary registered

Seven `command_type`s, all through `uow::execute` with receipts:

| Command | Purpose | Principal |
|---|---|---|
| `migration.open` | idempotent open/adopt of the operation row | operator |
| `migration.expand` | additive schema + book/period provision (§18.1.2) | operator |
| `migration.backfill.batch` | one bounded batch, driven by a leased P08 job | **replay principal** (§18.2) |
| `migration.verify` | parity report → P09 evidence (§18.1.5) | operator |
| `migration.activate` | approval-bound capability flip (§18.1.6) | operator |
| `migration.rollback` | pre-activation disable, non-destructive (§18.4) | operator |
| `migration.resume` | restore `resume_state`, bump `driver_epoch`, re-enqueue | operator |

The replay principal (`migration-replay`, kind `SERVICE_PRINCIPAL`,
membership with an EMPTY scope set) is the only identity allowed to run
`migration.backfill.batch` — `replay::require_replay` fences it, so an
operator ctx gets FORBIDDEN and the replay ctx has zero capabilities to
dispatch outbox/webhook/mail/payment/AI work (§18.2 b/c).

## 4. Driver / scheduler seam (no files changed here — guidance)

`run_backfill_once(registry, operator_ctx, spec)` is one pass over the
`migration.backfill.batch` job lane: claims leased P08 jobs
(handler-scoped `ClaimSpec`), runs each batch as a `migration.backfill.batch`
command under the operation's `ReplayContext`, then finalizes the job
fenced `(worker, fencing)`. Any worker loop (cron, deployment job, or a
dedicated runtime lane the controller wires later) can call it — the
lane is concurrency-safe: batch job dedupe keys are epoch-scoped
(`migration-backfill:{op}:{epoch}:{seq}`) while the batch command's
idempotency key is epoch-free (`migration:{op}:batch:{seq}`), so a
stale-epoch claimant replays the committed receipt instead of
double-posting.

`migration.resume` is the operator entry after a driver restart
(crash/redeploy): it restores `resume_state`, bumps `driver_epoch`, and
enqueues the continuation job; the leased-but-dead jobs from the old
epoch either replay harmlessly or dead-letter for operator review.

## 5. Activation binding contract

`migration.activate` requires `envelope.approval_id` carrying a P10
approval whose `bound_digest` equals
`digest::activation_intent_digest(entity_id, operation_id, book_id)` —
canonical payload `{"operation_id": <uuid>}` (the same material the
operator requests the approval with). `verify_binding` runs inside the
command UoW before the flip; `consume_binding` stamps
`consumed_command_id` + the `APPROVED_BY` evidence edge only after every
gate passed.
