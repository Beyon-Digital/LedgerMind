# C04 — Evidence

Real-Postgres proofs in `apps/core/tests-container/tests/finance_payables.rs`
(testcontainers, `postgres:11-alpine` / PostgreSQL 11 — the tag
`Postgres::default()` resolves to in testcontainers-modules 0.12.1; Docker
Engine 29.7.2; same byte-identical
`payables::ddl::TENANT_DDL` as the proposed migration
`m20261002_000128_create_finance_ap_lifecycle_v2`). Every test drives the
public service functions through the real `uow::execute` — receipts,
idempotency keys, `SET LOCAL search_path`, capability gates — and asserts
against raw SQL on the AP + kernel tables.

| Proof | What it shows |
|---|---|
| `bill_full_lifecycle_posts_and_materializes` | `register → submit → approve → post` in typed commands with receipts. Register returns `created=true`, `vendor_reference` + `lifecycle=RECEIVED`, no `duplicate_conflict`. Pre-approval `post` is DENIED `APPROVAL_REQUIRED` (§25 gate). Submit creates exactly one `approval.required` WorkItem whose `available_actions` carry `workflow.approval.decide` under `bill:approve`; the approval row's `bound_digest` is a 64-hex SHA-256 of the would-be post envelope. Post issues the BILL (`BILL-2026-*` number) through C02+P07 in one commit: `ap_open_items` lands `3060.0000|3060.0000|0.0000|USD|2026-07-01|OPEN` (Net-30 from the vendor terms); journal legs `2100:0.0000:3060.0000,5000:2600.0000:0.0000,2300:180×2,2300:100` (AP control CR gross, expense DR net, tax DR per component); event spine `REGISTERED>SUBMITTED>APPROVED>POSTED`; post stamps write-once on the row. |
| `rejected_bill_never_posts_then_resubmit_posts` | REJECT → post permanently blocked on that approval (`APPROVAL_STALE`/lifecycle guard); a fresh `submit` re-requests with a bumped `request_nonce` → a NEW approval row; second APPROVE posts normally. Bill approval never releases money. |
| `sod_blocks_requester_self_approval` | The requesting principal's own `decide` is denied `self_approval` by P10's `requester_neq_approver` approver spec — the denial is a recorded outcome, not a crash. |
| `cancel_revokes_pending_approval` | `cancel` on a submitted bill revokes the live approval (terminal `REVOKED`); a later decide on it is refused. |
| `duplicate_reference_conflicts_dedupe_and_override` | Same vendor + same vendor reference: replay with the same idempotency key dedupes (`created=false`, same `bill_id`); a different spec under a new key with the same ref is NOT silently merged — it returns `duplicate_conflict=true` + `work_item_id` (conflict WorkItem) with `ref_serial` staying `1` (conflicts burn no serial). `resolve_duplicate` CONFIRM terminalizes the bill `DUPLICATE` and revokes its pending approval; OVERRIDE (`LEGITIMATE`) stamps `OVERRIDDEN` and preserves the bill for its own lifecycle. |
| `fuzzy_duplicate_flags_review_and_legitimate_clears` | Same vendor + same declared total/currency + invoice date inside the window but a *different* vendor reference: registration succeeds and flags a review (suspect WorkItem) — the ambiguous-legitimate case §25 demands is preserved, not blocked; resolving LEGITIMATE clears the flag (`OVERRIDDEN`). |
| `concurrent_submits_converge_on_one_approval` | N parallel `submit`s on one bill under a `RaceGate`: exactly one approval request exists afterwards; every commit observes the same `approval_id` — no double-approval, no split state. |
| `concurrent_posts_one_commits` | Parallel `post`s on an approved bill: exactly one commits the journal + open item; the loser takes a recorded denial/conflict — never two journals, never two open items. |
| `beneficiary_revision_move_invalidates_pending_post` | Bank-detail change on the vendor's beneficiary chain after the approval was granted → `post` is DENIED `APPROVAL_STALE` (`beneficiary_moved`): the approval pinned `beneficiary_id` + `beneficiary_revision` at request time and post re-verifies against the live chain (§11 beneficiary gating). |
| `beneficiary_move_blocks_declared_payment_apply` | Same pin enforced on the allocation path: a beneficiary revision move between approval and `allocation.apply` invalidates the payment approval — the apply is refused. |
| `payment_applies_reduce_balance_and_settle` | Typed payment applications decrement `open_amount` via `ap_allocation_events` only (`3060 → residual → 0`); the item transitions `OPEN → SETTLED` exactly when allocated equals original; balance always equals event recomputation. |
| `debit_note_settlement_applies_to_bill_item` | A vendor DEBIT_NOTE issued through C02 materializes an `ap_settlement_sources` row and applies against the bill's open item through the same `allocation.apply` — no new journal (it posted at issue). |
| `concurrent_applies_never_overallocate` | Parallel applies competing for one residual under row locks: commits sum ≤ declared, losers get `INSUFFICIENT_RESIDUAL` recorded denials — balance can never go negative, exactly like AR. |
| `hold_blocks_apply_and_release_restores` | `open_item.hold` (`payment:prepare`) blocks `allocation.apply` while held; `release_hold` restores allocation — the hold is a typed lifecycle flag, not a status write. |
| `write_off_posts_relief_and_reversal_reopens` | `write_off` posts the relief journal under the command's own posting scope (`journal:adjust` + book/date → P07 period guard), moves the item `WRITTEN_OFF`; `allocation.reverse` appends the REVERSAL event, posts the mirrored journal, and reopens the item to the exact prior balance. |
| `voided_bill_absorbs_residual_on_close` | After `void_document` reverses the issue journal, `open_item.close` absorbs the residual through a `VOID_ABSORB` settlement + terminal APPLY event — the voided bill cannot be paid twice and cannot reopen. |
| `vendor_statement_aggregates_open_items` | `vendor_statement` returns all open items + their settlements for the vendor in one read (`party:read`-gated) — the payable-side counterpart of the AR statement. |

## Suite results (2026-10-02, `devin/c04-payables`)

- `cd apps/core && CARGO_INCREMENTAL=0 cargo test` — **195 passed / 0 failed /
  0 ignored**.
- `docker info` — Server 29.7.2 (`SKIP_DOCKER_TESTS` unset — nothing skipped).
- `CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml`
  (full suite, 33 test binaries incl. this lane) — **265 passed / 0 failed /
  0 ignored**; `finance_payables` alone **17 passed / 0 failed / 0 ignored**.
- `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings` (apps/core)
  — clean.
- `CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml
  --all-targets -- -D warnings` — clean.
- Suite was also re-run on the final tree after the last lint fixes
  (`finance_payables` scoped re-run): **17 passed / 0 failed / 0 ignored**.

## Concurrency & safety model (verified above)

- Lock order inside a command tx: bill `FOR UPDATE` first (all lifecycle
  transitions serialize on it), then open item `FOR UPDATE`, then settlement
  source — same direction as C03, no cross-command cycles.
- `post` re-reads the bill `FOR UPDATE` after issuing the document and asserts
  the converged state — write-once post stamps (`document_number`,
  `issue_journal_id`, `snapshot_digest`, `open_item_id`) are guarded by a DB
  trigger that only fires on `OLD.lifecycle = 'POSTED'`.
- Approval staleness is explicit: bound target `{commercial_document,
  header_id, expected_version}` + `bound_post_digest` + pinned
  `{beneficiary_id, beneficiary_revision}` — any move (source version,
  beneficiary revision, expiry, revoke, consume) lands as a typed
  `APPROVAL_STALE` reason, never a blind re-check.
- `ap_allocation_events.reverses_allocation_id` partial-UNIQUE → each apply
  reversible exactly once; `CHECK` bounds make `open_amount =
  original_amount − allocated_total ≥ 0` a storage-layer invariant.
- All AP writes pass through `BEFORE UPDATE` guard triggers enumerating the
  transition matrices (incl. `REJECTED → SUBMITTED|DUPLICATE` resubmit and
  `OVERRIDDEN → CONFIRMED` re-review edges) — no code path can write a
  generic status flip.
