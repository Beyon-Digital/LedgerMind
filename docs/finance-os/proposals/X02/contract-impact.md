# X02 — Contract impact

## New commands (v1 contract, additive only)

All seven run through `finance::commands::uow::execute` at
`contract_version = 1`, `posting = None`:

| Command | Capability | Purpose | Dedupe/identity |
|---|---|---|---|
| `treasury.cash_accounts.declare` | `policy:manage` | Declare/revise a cash mapping (role OPERATING_CASH / RESTRICTED_CASH / CLEARING + declared restricted portion) | `cash_key` revision chain — append-only; `supersedes` links the prior revision; latest revision wins |
| `treasury.assumptions.register` | `policy:manage` | Register an explicit forecast assumption (EXPECTED_INFLOW / EXPECTED_OUTFLOW / DEBT_SERVICE / TAX_OBLIGATION / INTERCOMPANY_IN / INTERCOMPANY_OUT) | `assumption_id`-keyed append-only revisions |
| `treasury.assumptions.withdraw` | `policy:manage` | Withdraw the current assumption revision | New `WITHDRAWN` row — never an UPDATE; `already_withdrawn` is FORBIDDEN |
| `treasury.forecast.run` | `report:export` | Capture `txid_current_snapshot()` cutoff, collect every source bound to it, fold FX via stored rates, project 13 weeks, persist the run + lines + manifest | `forecast_run_id` per command; replay of the same key returns the same run |
| `treasury.scenario.evaluate` | `report:export` | Evaluate a scenario model (receipt haircut %, payment delay weeks, extra outflows) as a SEPARATE model over a base run | `evaluation_id` per command; persisted with `disclosure = 'UNCERTAINTY_ESTIMATE_NOT_A_GUARANTEE'`, `calibrated = false` (CHECK-enforced) |
| `treasury.suggestions.propose` | `payment:prepare` | Record a cash-movement suggestion (targets + funding account + value date + connector) | `suggestion_id`-keyed append-only events; header mutable only via `row_version` CAS |
| `treasury.suggestions.apply` | `payment:prepare` | Cover-check the suggestion at its value date and create a NORMAL C05 payment intent via `settlements::intents::prepare` | `FOR UPDATE` on the suggestion + `row_version` CAS → `VERSION_CONFLICT` on race; cover = confirmed + scheduled-in − prior scheduled outflows, expected never counts |

## New read APIs (`audit:read` capability)

- `cash_positions(registry, ctx, entity_id, book_id)` — `totals.confirmed
  {booked, restricted, available}` / `totals.scheduled {inflows, outflows}`
  / `totals.expected {inflows, outflows, overdue_in}` plus per-account
  detail and the `expected_cash_is_not_available_funds` disclosure.
- `get_forecast(run_id)` — run + manifest + 79 persisted lines.
- `list_forecast_runs(limit)` — run headers with manifests.
- `list_scenario_evaluations(run_id?)` — scenario evaluations with the
  not-a-guarantee disclosure on every row.
- `list_suggestions(state?)` — suggestion headers + latest lifecycle.
- `list_cash_accounts()` / `list_assumptions()` — latest-revision views.
- `projection::manifest_of(&run)` / `projection::replay_projection(&manifest)`
  — pure functions; replay re-derives the projection digest from the
  manifest alone (the determinism proof surface).

## New tenant tables

`treasury_cash_accounts`, `treasury_assumptions`,
`treasury_forecast_runs`, `treasury_forecast_lines`,
`treasury_scenario_evaluations`, `treasury_suggestions`,
`treasury_suggestion_events`.

## Consumed contract surfaces (unchanged)

- `settlements::intents::prepare` + `settlements::c05::approve` — the
  ONLY path to money movement; treasury adds no release path, no intent
  mutation, no new connector.
- `reporting::sme::snapshot` visibility/witness helpers +
  `sme::types::SnapshotToken` — the forecast reads every source under
  the captured `txid_current_snapshot()`.
- `fx::rates::resolve` — all conversion binds a stored
  `rate_version_id` into the manifest `fx_provenance`; identity pairs
  never reach it (identity errors by contract).
- `commands::{uow, envelope, digest}` — command envelope, replay,
  canonical-JSON digests unchanged.
- `db::routing::with_tenant_connection` — every read/write stays
  search_path-scoped to the ctx tenant.

## Contract-level guarantees this lane adds

- Expected cash can never be read as spendable funds — the positions
  answer separates the three states structurally and carries the
  `expected_cash_is_not_available_funds` disclosure on every response.
- Every forecast carries its full provenance manifest — cutoff snapshot,
  per-source watermarks + stale verdicts, assumptions register, fx
  versions, `DETERMINISTIC_INPUTS` basis. A stale source can never
  produce a silent forecast.
- Uncertainty stays a separate model — scenario evaluations persist in
  their own table with a CHECK-enforced `UNCERTAINTY_ESTIMATE_NOT_A_GUARANTEE`
  disclosure and `calibrated=false`; the deterministic projection never
  blends them.
- Money movement stays exclusively C05 — suggestions produce ordinary
  payment intents + approval requests; `suggestions.apply` is a
  `payment:prepare` command, not a shortcut.
