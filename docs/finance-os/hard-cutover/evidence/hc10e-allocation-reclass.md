# HC10-E — `allocation.apply` advance↔control reclass (GL divergence fix)

Branch `finance-os-hard-cutover/hc10e-allocation-reclass`, base `finance-os-hard-cutover/integration` @ `d41c7a5`.

## Defect

`payments.unapplied.apply` (`settlements/payments.rs::apply_unapplied`) posts TWO legs: the allocation event AND the money reclass journal (AR: DR customer-advance / CR AR-control; AP: DR AP-control / CR vendor-advance). The lane-level `receivables.allocation.apply` / `payables.allocation.apply` allocated settlement residuals onto open items WITHOUT that reclass — so when the settlement's source was parked receipt/payment cash, GL diverged (control still showed the issued balance after the item settled; `reporting/control_tie_out` read AR 300 vs expected 0 on the HC10-A journey shape).

## Semantics implemented

**Reclass-on-apply for payment-backed settlements only.** The gate is the
existence of a `payment_records` row for the settlement
(`settlements::rows::get_payment_by_settlement`) — the same record
`payments.unapplied.apply` operates on. Sources that never parked cash
(credit-note / debit-note / write-off settlements, lazily created receipt
rows during `payments.*.record` in-flight targets) resolve to `None` and
post nothing — document-to-document allocations keep their existing
journaling (the credit note's GL leg already posted at document issue).

- `receivables.service::apply_allocation` / `payables.service::apply_allocation`
  compose `settlements::payments::reclass_apply_for_settlement` after
  `allocations::apply`, in the same transaction.
- `receivables.service::reverse_allocation` /
  `payables.service::reverse_allocation` compose
  `reclass_reverse_for_settlement` after `allocations::reverse` —
  symmetric with `payments.allocation.reverse::finish_reversal`.
- Apply legs: AR `DR CustomerAdvance / CR ArControl`, AP
  `DR ApControl / CR VendorAdvance`; reverse legs are the mirrored pair.
  Same account-role resolution (`account_roles::resolve_account` on the
  payment's book/currency), same `format_money` exact-money lines, same
  synthetic idempotency keys (`pay:{payment_id}#apply:{command_id}` /
  `pay:{payment_id}#reverse:{allocation_id}`), same descriptions
  (`unapplied cash apply {source_ref}` / `allocation reversal
  {source_ref}`), same `UnappliedApplied` / `AllocationReversed` payment
  events.
- New command result fields (additive): `journal_id` and `payment_id`
  are present on `*.allocation.apply` / `*.allocation.reverse` results —
  non-null when a reclass posted, `null` for document-sourced
  settlements. `BOOK_JOURNAL` business id + `EFFECT_JOURNAL` effect are
  emitted on the receipt when a journal posts.
- `envelope.posting`: `ApplySpec`/`ReverseSpec` carry no `book_id` on
  apply, so the service pre-reads the settlement row
  (`settlement_book` helper; `payables::rows::get_settlement_by_ref`
  added — plain SELECT, non-FOR-UPDATE, before the existing
  `_for_update` variant). A settlement that doesn't exist yet can never
  be payment-backed → `posting=None` is correct.
- **FX legs**: none. `payments.unapplied.apply` posts no FX legs (the
  plain lane rejects `currency_mismatch`; settlement FX lives in the
  separate `finance/fx/settlement.rs` lane). Nothing added.
- **Idempotency**: journal dedupe keys are derived from
  `payment_id`+`command_id`/`allocation_id` — replaying a lane apply
  after `unapplied.apply` (or vice versa) on the same money can never
  double-post; the single `update_payment_unapplied` restamp converges.

## Where the machinery lives (reuse, not reimplementation)

`settlements/payments.rs` grew the shared leg builder + gates; the lane
services compose it. `settlements/corrections/engine.rs::post_reversal_reclass`
is deliberately left as its subtree-local journal-only copy — its header
documents the "this subtree may not touch C05 files" boundary, and the
corrections claw-back batches one `update_payment_unapplied` +
`cor_rows::append_event` over a per-allocation journal shape the shared
helper does not produce.

## Files touched / flagged

In-scope edits:

- `apps/core/src/finance/receivables/service.rs` — apply/reverse compose
  the shared helpers; doc contract updated (journal-posting commands now
  include allocation apply/reverse on payment-backed settlements);
  `settlement_book` pre-read helper.
- `apps/core/src/finance/payables/service.rs` — mirror.
- `apps/core/src/finance/payables/rows.rs` — `get_settlement_by_ref`
  (plain read) for the posting-scope pre-read.
- `apps/core/tests-container/tests/api_v2_surface.rs` — new
  `v2_allocation_reclass_tie_out` journey; `settlements` re-export added
  to the `mod finance` shim in `finance_receivables.rs` and
  `finance_payables.rs` (mechanical, required to keep the `#[path]`-
  include compile lanes resolving `crate::finance::settlements::*`).

**Flagged — `apps/core/src/finance/settlements/payments.rs` (allowed
path, edits flagged per lane spec):** factored the apply/reverse money
legs into `reclass_journal` (private) +
`reclass_apply_for_settlement`/`reclass_reverse_for_settlement` (pub);
`apply_unapplied` and `finish_reversal` now delegate to them. Behaviour
of the two original commands is unchanged (one observable refinement:
`unapplied.apply`'s outcome `journal_id` now serializes `null` instead
of vanishing in the impossible `applied==0` path — unreachable today
since `allocations::apply` rejects non-positive targets).

**Flagged — outside allowed paths, committed because the lane's own
change must compile:** `apps/core/tests/finance_receivables_shim.rs`
gained the same `pub mod settlements` re-export the container-test
shims needed (3 lines). Without it `cargo clippy --all-targets` fails on
the shim binary.

## Verification evidence

### Before (the HC10-A divergence, reproduced shape)

`receivables.allocation.apply` on a 300.0000 parked receipt left AR
control at 300.0000 while `expected` dropped to 0.0000 →
`control_tie_out` row `AR difference = 300.0000`, `clean = false`.

### After — `v2_allocation_reclass_tie_out` (container, public surface)

Full journey through `POST /api/v2/finance/commands/*` +
`GET /api/v2/finance/reads/reporting/control_tie_out`:

AR leg — `payments.receipt.record` 300.0000 (unapplied) →
`receivables.allocation.apply` onto the invoice's open item:
result `journal_id` + `payment_id` non-null → tie-out
`AR {gl_balance 0.0000, expected 0.0000, difference 0.0000}`,
`clean=true` → `receivables.allocation.reverse` →
`AR {gl 300.0000, expected 300.0000, difference 0.0000}` and the item
reopens (`open_amount 300.0000`, `lifecycle OPEN`).

AP leg — draft BILL 200.0000 → `payables.bill.{register,submit,
decide(approver≠submitter),post}` → `payments.payment.record` 200.0000
(unapplied) → `payables.allocation.apply`: `journal_id` non-null →
`AP {gl 0.0000, expected 0.0000, difference 0.0000}`, `clean=true` →
`payables.allocation.reverse` → `AP {gl 200.0000, expected 200.0000,
difference 0.0000}`.

Non-payment source — invoice 50.0000 + CREDIT_NOTE 50.0000
(`original_header_id` = the invoice) → `receivables.allocation.apply`
result `journal_id: null`, `payment_id: null`, tie-out `clean=true` —
no spurious reclass.

### Commands + counts

```bash
cd apps/core
CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings
#   Finished dev profile — 0 warnings (44s)
CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings
#   Finished dev profile — 0 warnings (46s)
SKIP_DOCKER_TESTS=0 cargo test --locked --manifest-path tests-container/Cargo.toml --test api_v2_surface
#   3 passed; 0 failed — 8.21s (v2_allocation_reclass_tie_out + the 2
#   pre-existing surface tests)
CARGO_INCREMENTAL=0 cargo test
#   200 passed; 0 failed (lib 130 + finance_context_values 25 +
#   document_math 7 + match_math 27 + properties 5 + shim 1 +
#   golden_parity 2 + workspaces 3)
```

Sibling suites over the touched paths (regression coverage):

```bash
SKIP_DOCKER_TESTS=0 cargo test --locked --manifest-path tests-container/Cargo.toml \
    --test finance_receivables --test finance_payables \
    --test finance_settlements --test finance_corrections --test finance_sme_reports
#   finance_receivables 19 ok · finance_payables 17 ok ·
#   finance_settlements 14 ok · finance_corrections 13 ok ·
#   finance_sme_reports 23 ok — 0 failures
```

## Patch files (out-of-scope fixes)

`patches/hc10e-issue-hook-void-reclass.patch` —
`receivables/issue_hook.rs::void_invoice` reverses standing allocations
through `allocations::reverse` directly (not the service), so voiding an
invoice that was settled by parked receipt cash frees the residual
without the reverse reclass — the same divergence class this lane fixes.
The patch composes `reclass_reverse_for_settlement` after each reversal
(no-op on document-backed settlements; `void_credit_note` needs nothing —
a credit-note settlement is never payment-backed). Applies after this
branch lands (needs `reclass_reverse_for_settlement` to exist).

## Blockers

None.
