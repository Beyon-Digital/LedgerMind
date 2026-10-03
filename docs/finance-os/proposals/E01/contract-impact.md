# E01 — Contract impact

## Capability mapping (§8.1 fixed vocabulary)

| Command | v1 capability |
|---|---|
| `fx.rates.publish` | `policy:manage` |
| `fx.rates.manual` | `journal:adjust` |
| `fx.receipt.record` / `fx.payment.record` / `fx.unapplied.apply` | `payment:record` |
| `fx.allocation.reverse` | `payment:reconcile` |
| `fx.revaluation.run` / `fx.revaluation.reverse` | `journal:adjust` |
| reads (`get_rate_version`, `get_revaluation`) | `party:read` |

All tokens already exist in `authorization::roles::capability` (P05
vocabulary) — no new capability names, no scope names, no seed rows.

## Command surface

Eight new `command_type` strings under the `fx.*` prefix
(`finance::fx::types::command`); `contract_version` = `CONTRACT_V1 = 1`,
matching the established v1 envelope contract — no envelope shape change,
no new idempotency semantics (same `uow::execute` keyed-command pipeline).

## Error vocabulary

No new codes — the lane reuses the fixed §vocabulary:
`RATE_REQUIRED`, `FORBIDDEN`, `NOT_FOUND`, `CONFLICT`,
`DUPLICATE_CONFLICT`, `INSUFFICIENT_RESIDUAL`, `RETRYABLE_CONFLICT`,
`APPROVAL_REQUIRED`, `FEATURE_UNAVAILABLE`, `PAYLOAD_INVALID`, and the
underlying lanes' codes surfaced through `FxError` From-impls
(`DocumentError::rate_required` etc. propagate unchanged).

`RATE_REQUIRED` is the blocking signal for a missing stored rate — an
approved manual rate via `fx.rates.manual` is the unblock path. There is
no silent default and no 1:1 fallback anywhere in the lane.

## Tables vs. the generic §11.3/§11.4 primitives

The lane adds only FX-side tables; balance truth stays in the existing
`ar_*`/`ap_*` event spines and `book_journal_*` (driven in-transaction
through C05 allocation/payment primitives — no third open-item or
journal table exists or was added):

| Table | Purpose |
|---|---|
| `fx_rate_versions` | Stored rate provenance — one row per feed drop or manual publication (source `FEED`/`MANUAL`, `source_name`, `version_label`, `effective_date`, `approved_by` for MANUAL). Append-only. |
| `fx_rates` | Rate rows under a version (`base`, `quote`, `rate NUMERIC(38,12)`, `value_date`). Append-only — a feed update is a new version row; posted amounts never move. |
| `fx_conversions` | Directional conversion ledger — `purpose` `ISSUE`/`SETTLE`/`PARK`/`REVERT`, subject linkage, source + functional amounts, signed `item_carry_delta`/`advance_delta`/`recognized`, `rounding_mode` + `rounding_residual`, bound `rate_version_id`/`rate_id`, `journal_id`. Append-only. |
| `fx_revaluation_runs` | Versioned schedule run — unique `(entity, book, policy_version, as_of_date)`, status `POSTED`/`REVERSED`, bound `rate_version_id`, write-once reversal stamps (guard trigger). |
| `fx_revaluation_lines` | Per-item revaluation row — `side` `AR`/`AP`, `transaction_open`, `prior_carry`, `revalued_carry`, signed `adjustment`, bound rate. Append-only. |

All money columns `NUMERIC(28,4)`, rates `NUMERIC(38,12)`, all ids
deterministic (SHA-256 content digests — replay converges to the same
row identity, `INSERT … ON CONFLICT DO NOTHING` + material compare).

## Lock ordering (P07 contract)

Pre-locked `FOR UPDATE` in sorted id order where rows converge
(`fx_rate_versions` by `rate_version_id`, `fx_revaluation_runs` by
`revaluation_id`, `payment_records` via `get_payment_for_update`); the
settlement allocation spine keeps its own C03/C05 ordering inside the
same transaction. No new lock class is introduced.

## Replay & pinning semantics

Every posting that consumed a rate stores `rate_version_id` +
`rate_id` + `direction` on the `fx_conversions` row; reversal
(`fx.unapplied.apply` carry consumption, `fx.allocation.reverse`,
`fx.revaluation.reverse`) re-derives its `BoundRate` from the *stored
leg's* `rate_id` — never from "the current feed". A `rate_version_id`
pin on `FxRecordSpec`/`RevaluationSpec` binds that exact version; a pin
that contains no rate for the pair is `RATE_REQUIRED`, not a fallback to
a newer version.

## Multi-currency allocations

Unchanged: disabled. `fx.receipt.record`/`fx.payment.record` require
`payment.currency == open_item.currency` per target
(`FORBIDDEN currency_mismatch`); no cross-currency allocation path was
wired.
