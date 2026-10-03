# C05 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; nothing else in the lane
touches those files. The module compiles standalone today via the
`#[path]`-include shim inside
`apps/core/tests-container/tests/finance_settlements.rs` — identical bytes to
the post-wiring build (`super::` resolves under `settlements`, `crate::`
through the test's shim tree).

## 1. `apps/core/src/finance/mod.rs`

```rust
pub mod settlements;
```

(add the line alphabetically between `receivables` and `workflow`; the
module's own `mod.rs` carries the doc-comment.)

## 2. `apps/core/migrations/tenant_template/` — allocate + register

Request: **tenant_template `000129`**. Migration package
`docs/finance-os/proposals/C05/migrations/m20261003_0000ALLOCATE_create_finance_settlements.{rs,sql}`
— rename `0000ALLOCATE` → the allocated revision, register the `mod` +
`Box::new(...)` lines next to the C04 `m20261002_000128` entries in
`apps/core/migrations/tenant_template/src/lib.rs`. The `.sql` is
byte-identical to `apps/core/src/finance/settlements/migrations/tenant.sql`
(`include_str!`ed as `finance::settlements::ddl::TENANT_DDL`).

DDL is idempotent (`CREATE TABLE IF NOT EXISTS`, `CREATE OR REPLACE
FUNCTION`, `DROP TRIGGER IF EXISTS` + `CREATE TRIGGER`); VARCHAR+CHECK
vocab — no new enum types, no DO-block enums needed, no `CREATE INDEX
CONCURRENTLY`. Three guard functions follow the C02/C03/C04
`commercial_document_guard` conventions:

- `st_payment_guard` — `payment_records`: `row_version` +1 CAS, frozen
  origin facts (party/book/currency/amount/date/funding/source_ref/channel/
  provider/evidence/settlement/beneficiary/linked/command), write-once
  `journal_id` + `intent_id` stamps, monotonic `event_seq`, lifecycle edge
  `RECORDED → REVERSED` only (REVERSED reserved for C06).
- `st_intent_guard` — `payment_intents`: `row_version` +1 CAS, material
  write-once (party/book/currency/targets/total/digest/beneficiary pin/
  funding/value date/connector), write-once `approval_id`/`effect_id`/
  `payment_id` stamps, lifecycle edges `PREPARED → APPROVED|REJECTED`,
  `APPROVED → RELEASED_SANDBOX|RELEASE_DISABLED|CANCELLED`.
- `st_append_only` — `payment_source_events`, `payment_events`,
  `payment_intent_events`: `BEFORE UPDATE OR DELETE` deny.

No `global_catalog` migration is needed — the lane ships no global-catalog
DDL (request **`000005`** unused unless the controller wants a catalog
row for the new capability vocabulary — see §4).

## 3. Command dispatch table

| `command_type` | handler (service) | capability | posting scope | `CommandTarget` |
|---|---|---|---|---|
| `payments.receipt.record` | `service::record_receipt` | `payment:record` | book + date | — |
| `payments.payment.record` | `service::record_payment` | `payment:record` | book + date | — |
| `payments.unapplied.apply` | `service::apply_unapplied` | `payment:record` | book + date | `payment_records/{payment_id}` + `expected_version` |
| `payments.allocation.reverse` | `service::reverse_allocation` | `payment:reconcile` | book + date | `allocation_events/{allocation_id}` |
| `payments.refund.record` | `service::record_refund` | `payment:reconcile` | book + date | `payment_records/{original_payment_id}` |
| `payments.chargeback.record` | `service::record_chargeback` | `payment:reconcile` | book + date | `payment_records/{original_payment_id}` |
| `payments.prepare` | `service::prepare` | `payment:prepare` | — | — |
| `payments.approve` | `service::approve` | `payment:approve` | — | `payment_intents/{intent_id}` |
| `payments.release` | `service::release` | `payment:release` | book + date | `payment_intents/{intent_id}` |

Reads: `service::get_payment`, `service::get_intent` gate on `party:read`.

Command-name constants live at `finance::settlements::types::command`
(`RECEIPT_RECORD`, `PAYMENT_RECORD`, `UNAPPLIED_APPLY`,
`ALLOCATION_REVERSE`, `REFUND_RECORD`, `CHARGEBACK_RECORD`, `PREPARE`,
`APPROVE`, `RELEASE`). `contract_version` = `types::CONTRACT_V1` (`"1"`).

## 4. Capability vocabulary (advisory)

`payment:prepare`, `payment:approve`, `payment:release` are new perimeter
scope names (P05 `capability::PAYMENT_PREPARE`/`PAYMENT_APPROVE`/
`PAYMENT_RELEASE` already exist in `authorization/roles.rs` — no registry
edit needed if they were provisioned under P05; verify the seeded scope
vocabulary covers them, otherwise a `global_catalog` seed row is the only
catalog touch).

Approval spec emitted by `payments.prepare`:
`{"kind":"capability","capability":"payment:approve","quorum":1,"sod":"requester_neq_approver"}`
— SoD enforcement needs the approver principal to differ from the
preparer; the workflow kernel implements `requester_neq_approver`
already (C04 bills use the same spec).

## 5. Effect kinds staged by the module (uow `NewEffect.effect_kind`)

`PAYMENT_RECORD`, `SETTLEMENT_SOURCE`, `ALLOCATION_EVENT`,
`BOOK_JOURNAL`, `WORK_ITEM` — published per command as business ids +
effect rows; no new outbox machinery. Sandbox release claims the staged
`external_effects` row through a targeted fenced `UPDATE` (the live path
never claims — it parks `RELEASE_DISABLED` + a `payments.release_disabled`
WorkItem in queue `payables`).

## 6. WorkItem queues + dedupe keys

| queue | dedupe_key | reason |
|---|---|---|
| `collections` | `st-dup:{payment_id}` | `payments.duplicate_review` — manual receipt flagged as a probable duplicate (never silent dedupe) |
| `payables` | `st-release-disabled:{intent_id}` | `payments.release_disabled` — live connector parked |
| `collections` | `st-chargeback:{payment_id}` | `payments.chargeback_review` — every chargeback records a review item |
