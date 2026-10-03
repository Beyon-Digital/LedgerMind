# O01 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; nothing else in the lane
touches those files. The module compiles standalone today via the
`#[path]`-include shim inside
`apps/core/tests-container/tests/finance_expenses.rs` — identical bytes to the
post-wiring build (`super::` resolves under `expenses`, `crate::` through the
test's shim tree).

## 1. `apps/core/src/finance/mod.rs`

```rust
pub mod expenses;
```

(add the line alphabetically between `evidence` and `master_data`; the module's
own `mod.rs` carries the doc-comment.)

## 2. `apps/core/migrations/tenant_template/` — register migration `000134`

Allocate id **tenant_template `000134`**. Migration package
`docs/finance-os/proposals/O01/migrations/m20261003_000134_create_finance_expenses.{rs,sql}`
— the `.sql` is byte-identical to
`apps/core/src/finance/expenses/migrations/tenant.sql` (which
`finance::expenses::ddl::TENANT_DDL` `include_str!`s). DDL is idempotent
(`IF NOT EXISTS` everywhere, `CREATE OR REPLACE FUNCTION`, `DROP TRIGGER IF
EXISTS` + `CREATE TRIGGER`); VARCHAR+CHECK vocab, no new enum types, no
`CREATE INDEX CONCURRENTLY`; guard triggers follow the C02/C04 conventions
(`expense_claim_guard` transition matrix + frozen origin columns +
write-once post stamps, `expense_append_only` on the claim event spine,
plus line/clearing/profile guards).

In `apps/core/migrations/tenant_template/src/lib.rs` add, next to the
latest registered migration:

```rust
mod m20261003_000134_create_finance_expenses;
// inside Migrator::migrations():
Box::new(m20261003_000134_create_finance_expenses::Migration),
```

No `global_catalog` migration is needed — the lane ships no global-catalog
DDL.

## 3. `apps/core/tests-container/tests/schema_diff.rs` — fold-in table list

Append the seven expenses tables to the `extra_tables` expected vec (they
sort after `evidence_*` / before `fiscal_*` — `expense_` < `fiscal_`):

```rust
"expense_card_clearings",
"expense_claim_events",
"expense_claim_lines",
"expense_claim_receipts",
"expense_claims",
"expense_policy_profiles",
"expense_policy_rates",
```

## 4. REST/router surface (optional for v1)

Command-type vocabulary for the controller's dispatch table:

| `command_type` | capability | posting scope |
|---|---|---|
| `expenses.claim.register` | `expense:draft` | — |
| `expenses.claim.submit` | `expense:draft` | — |
| `expenses.claim.decide` | `expense:approve` | — |
| `expenses.claim.post` | `expense:post` | book + accounting date |
| `expenses.claim.cancel` | `expense:draft` | — |
| `expenses.claim.resolve_duplicate` | `expense:draft` | — |
| `expenses.claim.void` | `expense:post` | book + accounting date |
| `expenses.claim.sync` | `expense:post` | — |
| `expenses.card.clear` | `payment:reconcile` | book + accounting date |
| `expenses.policy.upsert` | `expense:policy` | — |
| `expenses.policy.activate` | `expense:policy` | — |

The claim post consumes a P10 approval the same way `payables.bill.post`
does: `submit` evaluates the named policy set on the post intent envelope
and binds `source_version` to the bound draft header's `row_version`;
`post` re-derives `bound_post_digest` and verifies the approval before
issuing. Decide rides on `workflow.approval.decide` (`bill:approve`-style
capability is the lane's `expense:approve` request — see §5 note).

## 5. Notes for the controller

- **Capability names**: the lane checks `expense:draft` / `expense:approve` /
  `expense:post` / `expense:policy` (+ `payment:reconcile` on card clear and
  `payment:record` when a reimbursement allocation is recorded through
  settlements). If the program standardized on `bill:*`/`payment:*` only,
  rename the strings in `apps/core/src/finance/expenses/service.rs` — they
  are the only touchpoint.
- **Two payables inside one post/void**: the payables kernel derives its
  MATERIALIZED / VOID_ABSORB event identities as `digest(command_id, key)`,
  which collides when one command materializes or absorbs two payables.
  The lane runs the second (card) issue/void under a deterministic derived
  command slot (`expenses::digest::command_slot(command_id, "card-issue" |
  "card-void")`) inside the same commit — replay-consistent, no FK breaks
  (no `command_id` column in the affected tables is a foreign key). Flagged
  here so the controller knows the stamping is intentional; a kernel-level
  per-item salt would obsolete the slot.
- **Policy facts the set sees**: `amount`, `currency`, `personal_total`,
  `card_total`, `mileage_total`, `line_count`, `receipt_count`,
  `duplicate_state`, `employee_party_id`, `card_party_id`,
  `beneficiary_id`, `claim_reference` — the suite's `expenses` set uses
  `amount_gte` + `requester_neq_approver` SoD; nothing lane-private leaks
  into the P10 decision row beyond `command_type = 'expenses.claim.post'`.
- **Duplicate receipts are review, never merge**: same checksum or receipt
  number across claims flips `duplicate_state → SUSPECT` and creates a
  `expenses.duplicate_review` WorkItem (`required`); post is refused while
  SUSPECT and `resolve_duplicate` is the only way forward
  (OVERRIDDEN → postable, CONFIRMED → terminal `DUPLICATE`).
- **Rates are configuration**: mileage/per-diem amounts price only from
  versioned `expense_policy_rates` rows (effective-from/to windows, one
  ACTIVE profile per entity). No rate is generated or defaulted in code.
- Reads to add if wanted: claim/detail reads can reuse the existing
  `service` get/list helpers — none are required for the command path.
