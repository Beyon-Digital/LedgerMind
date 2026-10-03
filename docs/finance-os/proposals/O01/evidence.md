# O01 — Evidence

Real-Postgres proofs in `apps/core/tests-container/tests/finance_expenses.rs`
(testcontainers `postgres:17`, Docker running, `SKIP_DOCKER_TESTS` unset —
nothing skipped). Every test drives the public `service` functions through the
real `uow::execute` — receipts, idempotency keys, `SET LOCAL search_path`,
capability gates — and asserts against raw SQL on the expenses + kernel +
payables/settlement tables. The suite applies the byte-identical
`expenses::ddl::TENANT_DDL` proposed as migration `000134`.

| Proof | What it shows |
|---|---|
| `approved_claim_posts_exactly_one_payable` | `register → submit → approve → post` in typed commands. Submit evaluates the P10 `expenses` set on the would-be post envelope and binds the approval (`source_version` = bound draft header `row_version`); post issues the BILL through C02+P07 in one commit — exactly one `ap_open_items` row (150.0000 to the employee party) links back through `expense_claims.employee_header_id` (UNIQUE). A replayed `post` with the same idempotency key returns `Replay` and **no second payable** (asserted by row count). |
| `rejected_claim_never_touches_the_ledger` | REJECT terminalizes the approval; `post` is DENIED `APPROVAL_REQUIRED`; zero `ap_open_items`/`book_journals`/`ap_allocation_events` rows for the claim — and re-submit after rejection binds a fresh approval (`request_nonce` bump) that posts normally. Nothing resurrects on replay. |
| `duplicate_receipt_flags_review_workitem` | Same `checksum_sha256` + receipt number on a second claim: registration commits (no merge — both `claim_id`s exist) with `duplicate_state = SUSPECT` + a required `expenses.duplicate_review` WorkItem naming claim A; approved claim B still cannot `post` while SUSPECT (`duplicate_review_pending`); `resolve_duplicate` OVERRIDDEN clears + closes the WorkItem → posts; CONFIRMED terminalizes the claim `DUPLICATE` — never payable, never postable. |
| `personal_and_card_paid_lines_split` | Mixed claim posts TWO payables in one commit — employee item 100.0000, card-program item 200.0000 (different `open_item_id`s) — plus `expense_card_clearings` OUTSTANDING; the card half never reimburses the employee. |
| `mileage_rates_version_by_effective_date` | Mileage pricing reads only `expense_policy_rates` (v1 0.50/km → 100 km = 50.0000); a declared amount disagreeing with the computed amount is refused (`rated_amount_mismatch`); v2 activates 0.60/km from 2026-06-01 closing v1's window — same expense date re-prices to 60.0000 while a May date still resolves 0.50; exactly one ACTIVE profile per entity. |
| `concurrent_posts_commit_single_payable` | N parallel `post`s on one approved claim under a `RaceGate` barrier: exactly one commits the payable; losers take recorded denials (`APPROVAL_REQUIRED`/`VERSION_CONFLICT`/`RETRYABLE_CONFLICT`/`IDEMPOTENCY_CONFLICT`/`FORBIDDEN`) — single `ap_open_items` row afterwards. |
| `policy_deny_is_recorded_and_never_posts` | A 60000.0000 claim hits the `expenses` set's DENY rule: recorded `policy_denied` receipt, `policy_decisions` row (`command_type='expenses.claim.post'`, `outcome='DENY'`), claim stays `DRAFT|DENY` stamps + POLICY_DENIED event, zero approvals bound, `post` stays denied. |
| `posted_claim_voids_through_correction_lifecycle` | A partially-reimbursed claim refuses void (`claim_has_allocations` — recorded FORBIDDEN); an unsettled mixed claim voids end-to-end: mirrored reversal journals for both documents, both `ap_open_items` absorbed `CLOSED`, clearing `ABSORBED`, claim `VOIDED` + VOIDED event. |

## Suite results (2026-10-03, `devin/o01-expenses`)

- `cd apps/core && CARGO_INCREMENTAL=0 cargo test` — **195 passed / 0 failed /
  0 ignored**.
- `docker info` — Docker Engine running (`postgres:17` testcontainer);
  `SKIP_DOCKER_TESTS` unset — no DB suite skipped.
- `CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml`
  (full suite, 33 test binaries incl. this lane) — **366 passed / 0 failed /
  0 ignored**; `finance_expenses` alone **8 passed / 0 failed / 0 ignored**
  (re-run post-clippy/fmt: 8/0/0).
- `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings` (apps/core)
  — clean.
- `CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml
  --all-targets -- -D warnings` — clean.
- `cargo fmt --check` (workspace) + `rustfmt --check` on the module and the
  suite — clean.

## Concurrency & safety model (verified above)

- Lock order inside a command tx: claim `FOR UPDATE` first (all lifecycle
  transitions serialize on it), then bound draft header `FOR UPDATE`, then
  open items via C04's own ordering — same direction as the merged lanes.
- Approval binding: submit builds the would-be BILL draft(s) first under
  claim-derived identities (`{claim_id}:bound:{slot}`), binds the primary
  draft header's `row_version` as `source_version` + inside the P10 target's
  `expected_version`; post re-derives `bound_post_digest(ctx, claim_id,
  book_id, accounting_date, header_version)` and re-verifies
  `bound_header.row_version` — a stale draft version is a recorded
  `version_conflict`, never a silent drift.
- The card half of one post (or void) runs under
  `expenses::digest::command_slot(command_id, "card-issue"|"card-void")` —
  deterministic derived command id — because payables' event identities are
  `digest(command_id, key)` and two payables in one command would collide
  (`ap_open_item_events_pkey` / `ap_allocation_events_pkey`). Same commit,
  replay-consistent; documented in `registration.md` §5.
- `expense_claims` UNIQUE(entity_id, `employee_header_id`) + UNIQUE(entity_id,
  `card_header_id`) + `CHECK (card_total > 0 OR card_party_id IS NULL)` make
  the claim↔payable link structurally one-to-one and the company-paid
  distinction non-negotiable at the row level.
- Rates are configuration only: `resolve_rate` reads ACTIVE profile rates by
  effective window; nothing computes a mileage/per-diem amount in code.
