# C04 — Contract impact

## Capability mapping (§8.1 fixed vocabulary)

§8.1 already defines the AP-scoped tokens this lane consumes — no vocabulary
extension needed:

| Command | v1 capability |
|---|---|
| `bill.register` / `submit` / `cancel` / `resolve_duplicate` | `bill:draft` |
| `bill.decide` | `bill:approve` (SoD `requester_neq_approver` enforced inside P10) |
| `bill.post` / `open_item.materialize` | `bill:post` |
| `allocation.apply` | `payment:record` |
| `allocation.reverse` | `payment:reconcile` |
| `open_item.write_off` | `journal:adjust` |
| `open_item.hold` / `release_hold` | `payment:prepare` |
| `open_item.close` | `payment:record` |
| reads (`get_bill`, `list_bills`, `get/list_open_items`, `get_settlement`, `vendor_statement`) | `party:read` |

`PAYMENT_PREPARE` (`payment:prepare`) is new consumption of an existing §8.1
token — the hold/release pair is "payment preparation" on the payable item;
C05 will build the actual payment-run surface on it.

## Scope (§8.2 perimeter)

All AP capabilities map onto the existing perimeter scopes — no new scope
names: `bill:draft`/`bill:post`/`payment:*`/`journal:adjust` ← `ledger:write`;
`bill:approve` ← `invoice:approve`; `party:read` ← `ledger:read`. Granting
capability-name tokens alone does nothing (perimeter scope gates in
`authorization::roles::required_scopes`).

## Tables vs. the generic §11.3 primitives

Same convention as C03 — `ap_*`-prefixed tables, not the unprefixed names
§11.3 uses narratively:

| §11.3 concept | C04 table |
|---|---|
| payable document spine | `ap_bills` (+ `ap_bill_events`) |
| open item | `ap_open_items` (+ `ap_open_item_events`) |
| settlement source | `ap_settlement_sources` |
| allocation event | `ap_allocation_events` |

## Error vocabulary (§8.3 — no new codes)

Reuses the frozen set: `APPROVAL_REQUIRED`, `APPROVAL_STALE` (reasons
`beneficiary_moved` — new reason string on an existing code, `approval_consumed`,
`source_version_moved`, `approval_expired`, `approval_revoked`), `FORBIDDEN`
(reasons `self_approval`, `capability:*`, `submit_requires_received:*`,
`decide_requires_submitted:*`, `resolve_requires_suspect:*`,
`posted_converge_terminal:*`), `INSUFFICIENT_RESIDUAL`, `RETRYABLE_CONFLICT`,
`IDEMPOTENCY_CONFLICT`, `NOT_FOUND`, `DEPENDENCY_UNAVAILABLE`.
`beneficiary_moved` is the only novel *reason* string — it rides the existing
`APPROVAL_STALE` code so consumers need no new handling.

## REST/GraphQL surface

None — the lane is invoked through the command envelope (`command_type`
vocabulary in `registration.md` §5). REST routes, if any, are a controller
decision.
