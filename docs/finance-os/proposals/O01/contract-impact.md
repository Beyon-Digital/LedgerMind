# O01 — Contract impact

## Capability mapping (§8.1 vocabulary)

§8.1's capability list is explicitly open-ended ("initially including …").
The expenses lane introduces four expense-scoped tokens rather than
overloading `bill:*` — a claim is not a supplier bill, and SoD on
`bill:approve` must not silently grant expense approval. All four are
single check sites in `service.rs` if the controller prefers different
names:

| Command | v1 capability |
|---|---|
| `expenses.claim.register` / `submit` / `cancel` / `resolve_duplicate` | `expense:draft` (new token) |
| `expenses.claim.decide` | `expense:approve` (new token; SoD `requester_neq_approver` enforced inside P10 via the approval approver-spec) |
| `expenses.claim.post` / `void` / `sync` | `expense:post` (new token) |
| `expenses.policy.upsert` / `activate` | `expense:policy` (new token; the "policy manage" row of §8.1 scoped to the expense policy profile) |
| `expenses.card.clear` | `payment:reconcile` (existing) |

Reimbursement itself is **not** a lane command: the employee payable is a
plain `ap_open_items` row settled by C05 `payments.record` +
`payables.allocation.apply` under the existing `payment:record` capability —
`sync_claim` only observes those allocations and stamps
`reimbursement_state`/`reimbursed_at` on the claim.

## Perimeter scopes (§8.2)

Suggested mapping for the controller's `required_scopes` table —
`expense:draft`/`expense:post`/`expense:policy` ← `ledger:write`;
`expense:approve` ← `invoice:approve` (the existing approve-side scope);
`payment:reconcile`/`payment:record` unchanged. No new scope names needed.

## Types consumed, none mutated

- **C01/C02**: employees are PERSON parties (VENDOR + PAYEE roles), card
  programs are ORGANIZATION parties (VENDOR role); claims build BILL drafts
  (`documents::drafts` header+line rows under claim-derived identities) and
  issue them through `documents::issue` — receipts link via the C02 media
  row (`document_media_id` on `expense_claim_receipts`).
- **P10**: `policy::evaluate_and_record` + `approval::request/verify_binding/
  consume_binding/revoke` — claim post intents bind
  `{commercial_document, header_id, expected_version = bound draft
  row_version}` + the post envelope digest, identical shape to C04.
- **C04**: payables materialize on `issue_document` (the issue hook); the
  lane only calls `documents::issue`, `payables::lifecycle::close` (void
  absorb), and `payables::digest::open_item_identity` to name rows.
- **C05/C06**: reimbursement rides `settlements::payments::record` +
  `payables::allocation::apply`; the lane stores the applied amount on the
  claim row but writes no settlement tables itself.
- **P07**: all journals (issue + void mirror) post inside the same command
  transaction under the envelope's book+date posting scope.

## Serialization notes

- `expense_claims` UNIQUE(entity_id, employee_header_id) and
  UNIQUE(entity_id, card_header_id) make the claim→payable link
  structurally one-to-one; a second post replay re-derives the same bound
  draft and sees `lifecycle = POSTED` → recorded denial, never a second
  payable.
- Rejected/denied claims commit only claim-side evidence (policy stamps,
  decision row, POLICY_DENIED event) — no drafts survive the DENY path in
  `submit` (draft headers are stamped but the claim cannot reach `post`
  without a fresh bound approval).

## Known deviation flagged to the controller

The payables kernel derives event identities as `digest(command_id, key)`,
so one command that materializes or absorbs **two** payables needs a second
command-id namespace. The lane derives `expenses::digest::command_slot(
command_id, "card-issue" | "card-void")` — deterministic, replay-stable,
documented in `registration.md` §5. A future kernel change that salts event
identity with the open-item id would let the slot go away.
