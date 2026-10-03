# C06 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; nothing else in the
lane touches those files. The module compiles standalone today via the
`#[path]`-include shim inside
`apps/core/tests-container/tests/finance_corrections.rs` — the
corrections sources reference every dependency by absolute
`crate::finance::*` path, so they resolve identically under the real
crate tree (after wiring) and under the test's shim tree.

## 1. `apps/core/src/finance/settlements/mod.rs`

```rust
pub mod corrections;
```

(one line inside the existing C05 module — the subtree's own `mod.rs`
carries `pub mod ddl; pub mod engine; pub mod rows; pub mod service;
pub mod types;` and the doc comment.)

## 2. `apps/core/migrations/tenant_template/` — allocate + register

Request: **tenant_template `000131`** (next free after C05's
`000129`/`000130` family). Migration package
`docs/finance-os/proposals/C06/migrations/m20261003_0000ALLOCATE_create_settlement_corrections.{rs,sql}`
— rename `0000ALLOCATE` → the allocated revision, register the `mod` +
`Box::new(...)` lines next to the C05 entries in
`apps/core/migrations/tenant_template/src/lib.rs`. The `.sql` is
byte-identical to
`apps/core/src/finance/settlements/corrections/migrations/tenant.sql`
(`include_str!`ed as `finance::settlements::corrections::ddl::TENANT_DDL`).

DDL is idempotent: `CREATE TABLE IF NOT EXISTS`, `CREATE OR REPLACE
FUNCTION`, `DROP TRIGGER IF EXISTS` + `CREATE TRIGGER`, and two DO-blocks
that discover C05's unnamed check constraints by definition text (never
guessing a name — `linked_payment_id` marks the `payment_records` shape
check, `DUPLICATE_FLAGGED` marks the `payment_events` kind check), drop
them, and re-add widened named `c06_*` replacements:

- `c06_payment_shape` — C05's three per-kind shapes plus a fourth:
  `REFUND` may also be `IN`/`AP`/linked — the AP vendor refund (money a
  vendor returns).
- `c06_payment_event_kind` — C05's six kinds plus `REVERSED`,
  `CORRECTED` (events appended on the original record by the corrections
  lane).

`settlement_corrections` is the lane's own append-only registry
(`correction_id` PK, `kind` ∈ REVERSAL|CORRECTION|UNWIND, append-only
trigger). No new enum types (VARCHAR+CHECK), no `CREATE INDEX
CONCURRENTLY`. No `global_catalog` migration needed — no new capability
vocabulary.

## 3. Command dispatch table

| `command_type` | handler (`corrections::service`) | capability | posting scope | `CommandTarget` |
|---|---|---|---|---|
| `corrections.credit.apply` | `apply_credit` | `invoice:correct` (AR credit note) / `payment:record` (AP debit note) | book + date | `commercial_document/{header_id}` |
| `corrections.refund.apply` | `apply_refund` | `payment:reconcile` | book + date | `payment_records/{original_payment_id}` |
| `corrections.payment.reverse` | `reverse_payment` | `payment:reconcile` | book + date | `payment_records/{payment_id}` |
| `corrections.payment.correct` | `correct_payment` | `payment:reconcile` + `payment:record` | book + date | `payment_records/{original_payment_id}` |
| `corrections.credit.unwind` | `unwind_credit` | `invoice:correct` (AR) / `payment:record` (AP) | book + date | `commercial_document/{header_id}` |

Command-name constants live at
`finance::settlements::corrections::types::command` (`CREDIT_APPLY`,
`REFUND_APPLY`, `PAYMENT_REVERSE`, `PAYMENT_CORRECT`, `CREDIT_UNWIND`).
`contract_version` = C05's `types::CONTRACT_V1` (`"1"`).

## 4. Capability vocabulary (advisory)

No new capability names: `invoice:correct` already exists for C02
document corrections (AR credit-note apply/unwind reuses it — applying a
credit note against receivables is a receivable correction, the same
gate C02/C03 charged for note issuance), and `payment:record` covers the
AP debit-note side. `payment:reconcile` covers refunds, whole reversals
and corrections — the same gate C05 charges for
`payments.allocation.reverse`/`refund`/`chargeback`.
`corrections.payment.correct` requires BOTH `reconcile` and `record` —
it composes a reversal and a re-record inside one identity.

## 5. Effect kinds staged by the module (uow `NewEffect.effect_kind`)

`PAYMENT_RECORD`, `SETTLEMENT_SOURCE`, `ALLOCATION_EVENT`,
`BOOK_JOURNAL`, `WORK_ITEM`, `SETTLEMENT_CORRECTION` — all published as
business ids + effect rows; no new outbox machinery. `WORK_ITEM` is
reached only through C05's `payments::chargeback` (every chargeback
files its `payments.chargeback_review` item — queue `collections`,
dedupe `st-chargeback:{payment_id}`); the corrections lane opens no
queues of its own.

## 6. Ordering vs the C05 PR

The lane's `payment_events`/`payment_records` widenings assume C05's
tables exist (the DO-blocks `WHERE conrelid = '…'::regclass` fail loudly
otherwise). Land C05's `000130` first — the natural order C06 proposes
`000131`. The module itself is wired-independent: nothing in C05's
files is edited, only widened at the DB-check layer.
