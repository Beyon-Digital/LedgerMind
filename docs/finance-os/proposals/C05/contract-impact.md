# C05 — Contract impact

## Capability mapping (§8.1 fixed vocabulary)

| Command | v1 capability |
|---|---|
| `payments.receipt.record` / `payments.payment.record` / `payments.unapplied.apply` | `payment:record` |
| `payments.allocation.reverse` / `payments.refund.record` / `payments.chargeback.record` | `payment:reconcile` |
| `payments.prepare` | `payment:prepare` |
| `payments.approve` | `payment:approve` |
| `payments.release` | `payment:release` |
| reads (`get_payment`, `get_intent`) | `party:read` |

All tokens already exist in `authorization::roles::capability` (P05
vocabulary) — no new capability names; the approval approver-spec
`{"kind":"capability","capability":"payment:approve","quorum":1,
"sod":"requester_neq_approver"}` reuses the P10 mechanism unchanged.

## Scope (§8.2 perimeter)

`payment:record`/`reconcile`/`prepare`/`approve`/`release` map onto the
existing `ledger:write` perimeter scope; `party:read` onto `ledger:read` —
no new scope names.

## Tables vs. the generic §11.3/§11.4 primitives

The lane adds only MONEY-side tables. Balance truth stays in the
`ar_*`/`ap_*` event spines (driven in-transaction through the existing
typed allocation commands — no third open-item table exists or was added):

| §11.4 concept | C05 table |
|---|---|
| booked money event | `payment_records` (+ `payment_events` narrative spine) |
| provider-source identity claim | `payment_source_events` (unique on `entity_id,provider,source_event_id` — dedupe is independent of the caller idempotency key) |
| execution intent | `payment_intents` (+ `payment_intent_events`) |

## Error vocabulary (§8.3 — no new codes)

Reuses the frozen set: `FORBIDDEN` (reasons incl. `capability:*`,
`beneficiary_party_mismatch`, `beneficiary_inactive`, `party_mismatch`,
`book_mismatch`, `item_not_open`, `currency_mismatch`,
`original_not_receipt`, `residual_cover_short`, `release_state:*`),
`INSUFFICIENT_RESIDUAL`, `APPROVAL_STALE` (reasons `approval_expired`,
`approval_binding_mismatch`, `approval_consumed`, `beneficiary_moved`,
`state_unexpected:*`), `NOT_FOUND`, `VERSION_CONFLICT` (expected-version
CAS on `payment_records`), `DUPLICATE_CONFLICT` (provider-source
`material_digest` mismatch under a fresh key), `RETRYABLE_CONFLICT`
(settlement-claim race under concurrent identical-source recording),
`DEPENDENCY_UNAVAILABLE` (storage plumbing), `FEATURE_UNAVAILABLE`
(unmapped account role). No vocabulary extension.

## Command envelope / receipts (§6/§7 — no shape change)

`contract_version` is `types::CONTRACT_V1` (`"1"`); payloads carry the
spec fields only; results carry `payment_id`/`settlement_id`/`journal_id`
/`intent_id`/`approval_id`/`effect_id`/`work_item_id`/`unapplied_amount`/
`settlement_residual`/`deduplicated` + the allocation list — all snake-case
`serde_json::json!` values. Refund/chargeback results link the original
payment under `original_payment_id`/`linked_payment_id`; sandbox release
reports `provider_ref` `sandbox:{intent_id}` — never a real provider ref.

## Posting contract (§11.4 journal layout)

| Event | Legs (DR first) |
|---|---|
| `payments.receipt.record` | DR funding / CR `AR_CONTROL` (applied) / CR `CUSTOMER_ADVANCE` (unapplied) |
| `payments.payment.record` | DR `AP_CONTROL` (applied) / DR `VENDOR_ADVANCE` (unapplied) / CR funding |
| `payments.unapplied.apply` | DR advance / CR control |
| `payments.allocation.reverse` | DR control / CR advance (AP mirrored) |
| `payments.refund.record` / `payments.chargeback.record` | DR `CUSTOMER_ADVANCE` / CR funding |

Funding account is caller-declared (chart has no CASH/BANK role) and must
exist + be active; control/advance legs resolve through `account_roles`.
