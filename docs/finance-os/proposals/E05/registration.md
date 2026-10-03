# E05 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; nothing else in the
lane touches those files. The module compiles standalone today via the
`#[path]`-include shim inside
`apps/core/tests-container/tests/finance_intercompany.rs` — identical
bytes to the post-wiring build (`super::` resolves under `intercompany`,
`crate::` through the test's shim tree).

## 1. `apps/core/src/finance/mod.rs`

```rust
pub mod intercompany;
```

(add the line alphabetically between `integrations`/`jobs` and `ledger`
per the module's ordering; `finance/intercompany/mod.rs` carries its own
doc-comment.)

## 2. `apps/core/migrations/tenant_template/` — allocate + register

Request: **tenant_template `000137`**. Migration package
`docs/finance-os/proposals/E05/migrations/m20261003_0000ALLOCATE_create_finance_intercompany.{rs,sql}`
— rename `0000ALLOCATE` → the allocated revision, register the `mod` +
`Box::new(...)` lines after the O02 `m20261003_000136` entries in
`apps/core/migrations/tenant_template/src/lib.rs`. The `.sql` is
byte-identical to
`apps/core/src/finance/intercompany/migrations/tenant.sql`
(`include_str!`ed as `finance::intercompany::TENANT_DDL`).

DDL is idempotent (`CREATE TABLE IF NOT EXISTS`, `CREATE INDEX IF NOT
EXISTS`, `DO $$` widening block, `CREATE OR REPLACE FUNCTION`,
`DROP TRIGGER IF EXISTS` + `CREATE TRIGGER`); VARCHAR+CHECK vocab — no
new enum types, no `CREATE INDEX CONCURRENTLY`.

- The DO block widens the unnamed inline CHECK on
  `account_role_mappings.account_role` (C01, VARCHAR(31)) — drops the
  constraint discovered via `pg_get_constraintdef ILIKE '%AR_CONTROL%'`
  and re-adds `account_role_mappings_role_check` with the existing
  fourteen-role vocabulary (post-E01) plus `INTERCOMPANY_DUE_FROM` and
  `INTERCOMPANY_DUE_TO` (C06/E01 widening precedent; the lane resolves
  roles by string so no C01 enum edit is needed). The block is guarded
  by `IF NOT EXISTS account_role_mappings_role_check` — if a later lane
  already re-added the named constraint it is a no-op, so the
  vocabulary list must be re-verified at merge time against the
  integration head (any lane that landed after E01 may have appended
  roles; the final constraint must carry the union).
- `ic_operations` — one table, BOTH planes (ADR-07): each entity's
  tenant schema carries its own saga copy (`recorded_side` 'A'/'B'),
  linked by `(entity_id, correlation_id)` UNIQUE + shared
  `intent_digest`. Spine CHECKs force the due-to/due-from legs:
  `recorded_side='A' → debit_role='INTERCOMPANY_DUE_FROM'`,
  `recorded_side='B' → credit_role='INTERCOMPANY_DUE_TO'`,
  `debit_role <> credit_role`, `transaction_amount > 0`.
- `ic_append_only()` — `BEFORE DELETE` deny on `ic_operations` (the saga
  is an audit trail; compensation is a new journal, never a deletion).
- `ic_state_guard()` — `BEFORE UPDATE`: `row_version` +1 CAS, frozen
  identity fields (operation/entity/correlation/side/counterpart/kind/
  currency/amount/date/book/roles/rate pin/intent digest/preparer/
  create stamp), write-once `committed_journal_id` +
  `compensation_journal_id`, terminal walls
  (`RECONCILED|COMPENSATED|REJECTED|FAILED` admit no further state
  change), and the per-side edge whitelist:

  ```
  A: PREPARED → SIDE_A_COMMITTED|FAILED
     SIDE_A_COMMITTED → SIDE_B_COMMITTED|COMPENSATION_REQUIRED|FAILED
     SIDE_B_COMMITTED → RECONCILED|FAILED
     COMPENSATION_REQUIRED → COMPENSATED|FAILED
  B: PENDING_ACCEPTANCE → SIDE_B_COMMITTED|REJECTED|FAILED|COMPENSATED
     SIDE_B_COMMITTED → RECONCILED|FAILED
  ```

No `global_catalog` migration is needed — no new capability names (see
contract-impact.md); the controller's **`000005`** slot stays unused.

## 3. Command dispatch table

| `command_type` | handler (`intercompany::service`) | capability | posting scope | `CommandTarget` |
|---|---|---|---|---|
| `intercompany.operation.prepare` | `prepare_operation` | `journal:post` | — | `ic_operations/{entity_id}:{correlation_id}` |
| `intercompany.operation.commit` | `commit_side_a` | `journal:post` | book + date | `ic_operations/{entity_id}:{correlation_id}` |
| `intercompany.counterpart.accept` | `accept_counterpart` | `journal:post` | book + date | `ic_operations/{entity_id}:{correlation_id}` |
| `intercompany.counterpart.reject` | `reject_counterpart` | `journal:post` | — | `ic_operations/{entity_id}:{correlation_id}` |
| `intercompany.operation.compensation_required` | `mark_compensation_required` | `journal:adjust` | — | `ic_operations/{entity_id}:{correlation_id}` |
| `intercompany.operation.compensate` | `compensate_operation` | `journal:adjust` | book + date | `ic_operations/{entity_id}:{correlation_id}` |
| `intercompany.operation.reconcile` | `reconcile_operation` | `payment:reconcile` | — | `ic_operations/{entity_id}:{correlation_id}` |

Reads: `service::get_operation`, `service::list_operations` gate on
`party:read`.

Command-name constants live at
`finance::intercompany::types::command` (`OPERATION_PREPARE`,
`OPERATION_COMMIT`, `COUNTERPART_ACCEPT`, `COUNTERPART_REJECT`,
`OPERATION_MARK_COMPENSATION`, `OPERATION_COMPENSATE`,
`OPERATION_RECONCILE`). `contract_version` = `types::CONTRACT_V1` (`1`).

`CommandTarget.expected_version` is `None` — saga concurrency rides the
`ic_state_guard` row_version CAS + `uow` command-key idempotency, not
target fencing (same choice as the fx lane's untargeted commands).

### Command payloads (envelope `payload`)

- `operation.prepare`: `{ correlation_id, counterpart_entity_id,
  transaction_currency, transaction_amount, accounting_date, book_id,
  side_b: { counterpart_tenant_id, book_id, accounting_date,
  debit_role, credit_role, rate_version_id? }, description? }` —
  `debit_role` is fixed `INTERCOMPANY_DUE_FROM` on side A by CHECK; the
  caller passes only the residual leg per side.
- `operation.commit`: `{ correlation_id }` — everything else is on the
  PREPARED row (frozen by trigger).
- `counterpart.accept`: `{ correlation_id, approval_id }` — the
  approval must be a P10 row bound to this operation
  (`bound_digest = accept_bound_digest(...)`, `source_kind =
  'ic_operations'`, `source_version` = the B row's live version);
  `verify_binding` runs BEFORE the state check so a replayed accept on
  a consumed approval surfaces `APPROVAL_STALE`, not FORBIDDEN.
- `counterpart.reject`: `{ correlation_id, reason }`.
- `operation.compensation_required` / `operation.compensate` /
  `operation.reconcile`: `{ correlation_id }` (+ `reason` /
  `description` where meaningful).
- SoD on the recovery path: `mark_compensation_required` and
  `compensate_operation` deny `principal == prepared_by` — the actor
  who committed side A can never flag or post its own compensation.

## 4. Cross-plane transport wiring (outbox → counterpart inbox)

The lane ships two substrate adapters; the controller registers them
with the jobs runners (P08 `finance::jobs::worker`):

```rust
// on each entity's executor, after DbRegistry is built:
let ic_transport = finance::intercompany::IcTransport::new(registry.clone());
let ic_inbox: Arc<dyn worker::InboxHandler> =
    Arc::new(finance::intercompany::IcInbox::new(ctx.clone(), registry.clone()));
```

- Outbox side: every saga command stages one `outbox` event on
  `channel = "intercompany"` (`types::CHANNEL`) inside the same tenant
  transaction that commits the journal/state change — the event is
  durable BEFORE the command returns, so a crash between "committed
  locally" and "delivered remotely" is impossible to lose (P08
  OUTCOME_UNKNOWN parking is untouched).
- `worker::drain_outbox_once(registry, ctx, &ic_transport,
  types::CHANNEL, &claim_spec)` — `IcTransport::deliver` parses
  `payload.counterpart.tenant_id` (+ `entity_id` as a sanity field),
  resolves the target plane via `routing::resolve_target`, and records
  the event through `inbox::record` on the COUNTERPART's database.
  Proof payload = `{ message_id, duplicate }` — a re-delivered event is
  flagged duplicate, never re-dispatched.
- `worker::process_inbox_once(registry, ctx, &ic_inbox, &claim_spec)` —
  `IcInbox::handle` dispatches on `payload.event`
  (`ic.intent.v1|ic.committed.v1|ic.rejected.v1|ic.reconciled.v1|
  ic.compensated.v1`) under the receiving plane's own
  `ResolvedExecutionContext` — receiver authorization is evaluated on
  the receiver's context, never the sender's (no impersonation).

Wire the two runners wherever the controller schedules per-tenant job
passes (P08 harness already loops both); the lane needs no other
scheduler changes.

## 5. What the lane does NOT need

- No API/router/GraphQL changes — the command table above is the whole
  surface (callers reach it through the existing command gate).
- No `ledger/command.rs`/`projections.rs` edits — journals go through
  `posting::commit_journal` like every sibling lane.
- No `db/routing.rs` edits — cross-plane delivery reuses
  `routing::resolve_target` + `with_tenant_connection` unchanged.
- No work-item schema changes — the lane files `IC_COUNTERPART_PENDING`,
  `IC_RECONCILE_DUE`, `IC_COMPENSATION_REQUIRED`, `IC_CONFLICT` items
  through the P10 `workitem` writer (new `kind` values only — the table
  is VARCHAR-typed; no migration needed for new kinds).
- No seed rows — role mappings for `INTERCOMPANY_DUE_FROM` /
  `INTERCOMPANY_DUE_TO` are book-level configuration a tenant admin
  posts through the existing `account_role_mappings` path (same
  convention as `BANK_FEES`/`SUSPENSE`).
