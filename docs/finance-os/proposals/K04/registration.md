# K04 — registration.md (controller-facing)

Sandbox PSP connector contracts under `finance::integrations::payments`.
Everything a shared-surface owner must apply; nothing in this package
touches `controller_owned_paths`.

## 1. Module wiring (one line, root-side)

The K04 subtree declares itself a leaf of the C07 integrations parent.
Controller applies ONE line:

```rust
// apps/core/src/finance/integrations/mod.rs
pub mod payments;   // K04 — PSP connector contracts
```

No other edits to `integrations/mod.rs` (C07's delivery exports stay
untouched). The new parent path resolves to
`apps/core/src/finance/integrations/payments/mod.rs`, which re-exports
`connector`, `connections`, `ddl`, `digest`, `dispatch`, `error`,
`recover`, `rows`, `service`, `settlement`, `types`, `webhooks`.

## 2. Migration proposal

`migrations/m20261003_0000ALLOCATE_create_finance_psp_connectors.{rs,sql}`
— tenant_template revision requested: **allocate `000133`** (next free
tenant_template id per the dispatch). Rename `0000ALLOCATE` → `000133`
in the filename and register in `migrations.json`.

Canonical SQL is `include_str!`ed byte-identical from
`apps/core/src/finance/integrations/payments/migrations/tenant.sql` —
the same bytes the container suite executes (`ddl::TENANT_DDL`).

Creates (tenant schema): `provider_connections`,
`provider_dispatches` + `psp_dispatch_guard()` typed-transition trigger,
`provider_events`, `provider_settlement_reports`,
`provider_settlement_lines`. Idempotent DDL — DO-block enums,
`IF NOT EXISTS`, no `CREATE INDEX CONCURRENTLY`, no `MAX()+1`.

## 3. Command vocabulary added (all typed through `uow::execute`)

| operation | capability | module |
|---|---|---|
| `psp.connection.open` | `payment:release` | `connections` |
| `psp.connection.request_activation` | `payment:release` | `connections` |
| `psp.connection.activate` | `payment:release` (approver carries `payment:approve`) | `connections` |
| `psp.dispatch.submit` | `payment:release` | `dispatch` |
| `psp.webhook.receive` | `payment:reconcile` | `webhooks` |
| `psp.dispatch.reconcile` | `payment:reconcile` | `recover` |
| `psp.dispatch.attest` | `payment:reconcile` | `recover` |
| `psp.settlement.pull` | `bank:import` | `settlement` |
| `psp.settlement.land` | `bank:import` | `settlement` |

Work-item queues used: `payables` (payment-surface ops),
`banking` (settlement/webhook surface).

## 4. Cross-module consumption (read-only — no edits needed)

- `settlements::payments::record` — settle path books money through it
  (channel `PROVIDER`, `provider_source {provider:"psp:{p}",
  source_event_id:"{conn}:{event}"}` → `payment_source_events` dedupe).
- `settlements::st_rows::{get_intent_for_update,update_intent_state}` —
  intent FOR-UPDATE + `ReleasedSandbox` link.
- `jobs::effects::{stage,mark_submitted,confirm,fail,report_ambiguous,
  request_cancel,reconcile}` — the `psp-submit:{intent_id}` effect and
  OUTCOME_UNKNOWN/dead-letter discipline.
- `jobs::inbox::{record,complete}` — `psp:{provider}:{conn_key}`
  connector dedupe + PROCESSING claim.
- `workflow::{approval::{request,decide}, verify_binding, consume_binding,
  workitem::create}` — activation gate + approval-consume + parked
  WorkItems.
- `banking::{imports::{stage,parse},commit::commit}` — the land path
  renders staged settlement lines to canonical CSV and drives the real
  K01 pipeline (same content-derived dedupe).
- `banking::rows::bank_import_rows(import_id)` is NOT needed by K04
  consumers; the lane reads `staged_row_id`/`bank_line_id` via its own
  query (positional join by `row_index`).

## 5. Conventions other lanes may rely on

- Provider-source identity: `provider="psp:{provider}"`,
  `source_event_id="{connection_key}:{external_event_id}"`.
- Effect `execution_key="psp-submit:{intent_id}"`; provider idempotency
  key `psp-pay:{intent_id}`; inbox `connector_id="psp:{provider}:{key}"`,
  `handler="psp.webhook"`.
- Intent connector column: `IntentConnector::Sandbox` dispatches only on
  SANDBOX-mode connections; `Live` only on ACTIVE LIVE connections —
  a LIVE connection in `PENDING_ACTIVATION` always denies with
  `psp.activation_required` (capability + activation approval gate).
- `payment.value_date` bookkeeping: the settle path books at the
  dispatch's frozen `value_date` (the intent's), so the webhook envelope
  carries no posting scope — `payments::record` period-checks the real
  booking date itself.

## 6. Test-crate shims

`finance_provider_payments.rs` `#[path]`-includes the module root and
shims `finance::integrations::payments` → `payments_base` inside its
`mod finance` (same shape as `finance_reconciliation.rs`). No other
test file needs the shim until a second lane consumes the module —
then mirror that block.
