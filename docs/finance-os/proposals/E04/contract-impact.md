# E04 — Contract impact

## New commands (v1 contract, additive only)

All run through `finance::commands::uow::execute` at `contract_version = 1`
with receipts + effects + audit in one tx. Posting-writing commands carry
a `posting` scope so the UoW takes the P07 period `FOR SHARE` guards in the
documented lock order.

| Command | Capability | Posting scope | Purpose / dedupe identity |
|---|---|---|---|
| `revenue.contract.create` | `policy:manage` | — | Create contract (DRAFT v1, `INITIAL`); validates currency/book/party + billing-sum = price + active posting accounts; emits `CREATED`. `contract_id` caller-or-digest derived |
| `revenue.contract.activate` | `policy:manage` | — | DRAFT → ACTIVE materializes billing + recognition schedules from the reviewed profile; emits `ACTIVATED`. `expected_version_no` CAS |
| `revenue.contract.modify` | `policy:manage` | — | ACTIVE + `expected_version_no` → supersede v1 schedules, write v2 (`PROSPECTIVE` or `CUMULATIVE_CATCHUP`); emits `VERSIONED`. Price floors (billed/recognized) checked BEFORE re-materializing |
| `revenue.contract.complete` | `policy:manage` | — | ACTIVE → COMPLETED; all pending schedule rows `CANCELLED`; emits `COMPLETED` |
| `revenue.contract.cancel` | `policy:manage` | — | DRAFT/ACTIVE → CANCELLED only when nothing billed/recognized; emits `CANCELLED` |
| `revenue.billing.execute` | `invoice:issue` | yes | Bill one due `rev_billing_events` row: Dr billing acct / Cr deferral acct via P07; emits `BILLED` with real `journal_id`/`head_seq`/`source_event_id` echoed on dedupe |
| `revenue.credit.issue` | `invoice:issue` | yes | Credit bounded by `billed − recognized` deferred position; reverses through P07; emits `CREDITED`; credit events append-only |
| `revenue.recognition.execute` | `journal:adjust` | yes | Recognize one PENDING occurrence: Dr deferral / Cr revenue via P07; emits `RECOGNIZED`. Structural idempotency — replay echoes the same journal facts |
| `revenue.schedule.scan` | `invoice:issue` and/or `journal:adjust` per `kind`; the worker's daily scan needs only `invoice:draft`, because activating the contract is the approval | — | Enqueue due billing/recognition jobs (dedupe `rev-{kind}-exec:{id}`); `enqueue:false` dry-run reports due counts |
| `revenue.contract.position` | `report:export` | — | Aggregate: transaction price, billed, recognized, deferred, unbilled, `reconciles` flag + per-obligation breakdown |

## Bounded recognition profiles (§14.4)

`recognition_profile` is **code, selected by an authorized actor at
create/modify** — never inferred. This lane ships exactly one reviewed
profile:

- `STRAIGHT_LINE_MONTHLY` — equal monthly slices over `[service_start,
  service_end)`; remainder lands on the final slice so Σ schedule =
  allocated price exactly.

Any other profile string reports
`FeatureUnavailable`/`unreviewed_profile` at spec-parse — no silent
fallback, no LLM choice. Usage/milestone/variable-consideration profiles
land as their own fixtures + activation in later work.

Modification policies (chosen explicitly on `revenue.contract.modify`):
`PROSPECTIVE` (prorate `price − recognized` over remaining weighted
obligation terms) and `CUMULATIVE_CATCHUP` (target per obligation =
`round4(allocated × elapsed_fraction)`; one contract-level `CATCHUP`
occurrence for the delta — negative catch-up deltas are forbidden:
`modification_catchup_negative`).

## New tenant tables

`rev_contracts`, `rev_contract_versions`, `rev_obligations`,
`rev_billing_events`, `rev_credit_events`, `rev_recognition_occurrences`,
`rev_contract_events` — additive only; no existing table/column/trigger
changes.

## New durable job handlers

`revenue.billing.execute` v1, `revenue.recognition.execute` v1 — enqueue
via `revenue.schedule.scan`; register through
`service::register_jobs(&mut registry, resolved_ctx)`.

## Behavior guarantees (§14.4/§25 acceptance mapped)

- **Billing ≠ recognition**: separate rows, separate commands, separate
  journal legs bound only by explicit schedules — an annual invoice posts
  the full Dr AR / Cr deferral while recognition accrues monthly.
- **Idempotent occurrence**: `UNIQUE(contract_version_id, obligation_id,
  period_start, occurrence_kind)`; execute is PENDING→RECOGNIZED CAS;
  deduped replay echoes stored journal facts (`get_journal` → real
  `head_seq`/`source_event_id`) — a race between two executors converges
  to exactly one posting.
- **Reconciliation**: `position` returns `reconciles = (recognized +
  deferred == billed) && (billed ≤ price) && per-obligation invariants` —
  exact Decimal arithmetic, no float anywhere; `NUMERIC(28,4)` /
  Monetary_String via `render::format_money`.
- **Modification = new version**: head `current_version_no` monotonic;
  superseded rows frozen (`SUPERSEDED`/`CANCELLED`), new version carries
  `modification_kind` + fresh obligations/schedules.
- **No inferred policy**: profile + posting accounts are required inputs
  of the spec, validated against the active chart; inactive accounts
  refuse (`inactive_account`), posting before schedule refuses.
- **Source evidence**: `rev_contract_events` is an append-only per-contract
  spine (CREATED/ACTIVATED/VERSIONED/BILLED/RECOGNIZED/CREDITED/
  COMPLETED/CANCELLED) carrying command_id + payload digest per emission;
  effects recorded on every command receipt.

## Known limits

- One profile shipped; deferred/usage/milestone variants unreviewed →
  unavailable.
- `CUMULATIVE_CATCHUP` computes elapsed fraction over the obligation's
  own service window; negative deltas are refused rather than posted.
- Scan driver scheduling is controller-owned (registration.md §5).
