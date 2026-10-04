# C06 — Contract impact

## Capability mapping (§8.1 fixed vocabulary)

| Command | v1 capability |
|---|---|
| `corrections.credit.apply` (AR credit note) / `corrections.credit.unwind` (AR) | `invoice:correct` |
| `corrections.credit.apply` (AP debit note) / `corrections.credit.unwind` (AP) | `payment:record` |
| `corrections.refund.apply` / `corrections.payment.reverse` | `payment:reconcile` |
| `corrections.payment.correct` | `payment:reconcile` + `payment:record` |

All tokens already exist in `authorization::roles::capability` — no new
capability names. `correct` requires both gates because it composes a
reversal and a re-record under one identity; the check is conjunctive,
not a new composite token.

## Scope (§8.2 perimeter)

All five commands map onto the existing `ledger:write` perimeter scope —
no new scope names.

## Tables vs. the generic §11.3/§11.4 primitives

The lane adds ONE owned table and widens two C05 checks:

| Concept | C06 artifact |
|---|---|
| Correction registry (reversal/correction/unwind facts) | `settlement_corrections` — append-only, links original payment or note subject to compensating facts (corrected record, mirror journal, moved amount) |
| AP vendor refund shape | `payment_records` `c06_payment_shape` adds `REFUND`/`IN`/`AP`/linked — a vendor returning money is still a linked money event, not a new table |
| Corrections event vocabulary | `payment_events` `c06_payment_event_kind` adds `REVERSED`, `CORRECTED` — events appended on the ORIGINAL record; no settlement/allocation/payment row is ever edited |

Balance truth stays in `ar_*`/`ap_*` event spines — corrections only
ever drive the lanes' typed `allocations::{apply,reverse}` inside the
same `uow`. Credit application reuses C05's locked `payments` apply
path with the note's settlement as the source.

## Error vocabulary (§8.3 — no new codes)

Reuses the frozen set: `FORBIDDEN` (reasons incl. `capability:*`,
`terminal_record`, `already_reversed`, `linked_record_terminal`,
`book_mismatch`, `currency_mismatch`, `refund_not_ar`/
`chargeback_not_ap`, `residual_cover_short`, `clawback_not_standing`,
`note_not_voided`, `note_unapplied`, `party_mismatch`,
`original_not_correctable`), `INSUFFICIENT_RESIDUAL`,
`RESOURCE_NOT_FOUND` (`allocation_not_found`, `item_not_found`,
`settlement_not_found`), `VERSION_CONFLICT` (row CAS +
CommandTarget expected-version), `RETRYABLE_CONFLICT` (concurrent
correction races), `UNBALANCED_POSTING`, `RATE_REQUIRED`,
`APPROVAL_REQUIRED`-family passthroughs from the lanes,
`FEATURE_UNAVAILABLE` (unmapped account role). No vocabulary extension.

## Command envelope / receipts (§6/§7 — no shape change)

`contract_version` is `"1"`; payloads carry spec fields only; results
carry `correction_id`/`payment_id`/`settlement_id`/`journal_id`/
`mirror_journal_id`/`corrected_payment_id`/`reversed_allocations`/
`clawbacks`/`unapplied_amount`/`settlement_residual`/`unwound` —
snake-case `serde_json::json!` values. Replay returns the recorded
outcome byte-for-byte (verified by `correction_replay_is_byte_stable`).

## Posting contract (§11.4 journal layout — additions only)

| Event | Legs (DR first) |
|---|---|
| whole reversal — per-allocation reclass (byte-identical to C05's `payments::reverse`) | AR `DR AR_CONTROL / CR CUSTOMER_ADVANCE`; AP `DR VENDOR_ADVANCE / CR AP_CONTROL`, key `pay:{payment}#reverse:{alloc}` |
| whole reversal — residual money mirror | AR `DR CUSTOMER_ADVANCE / CR funding`; AP `DR funding / CR VENDOR_ADVANCE` (skipped at zero residual) |
| refund / chargeback money event | C05's own `DR CUSTOMER_ADVANCE / CR funding` (AR money-out, linked) |
| AP vendor refund | `DR funding / CR VENDOR_ADVANCE` (AP money-IN, linked) |
| credit apply | C05's `DR advance / CR control` per allocation (note-backed settlement as source — the apply path is unchanged, only the settlement origin differs) |

Correction (re-record) posts whatever journal its `payments::record`
composition posts — the reversal half + the new record's journal both
exist as facts under the one command identity. A bookkeeping reversal
never claims provider cancellation: no provider call, no effect claim —
the bank nets to zero inside the same tx.
