# C03 — Evidence

Real-Postgres proofs in `apps/core/tests-container/tests/finance_receivables.rs`
(testcontainers; same byte-identical `receivables::ddl::TENANT_DDL` as the
proposed migration `m20261002_000126_create_finance_ar_lifecycle_v2`).

| Proof | What it shows |
|---|---|
| `materialize_at_issue_frozen_and_idempotent` | Open item materializes only at ISSUE — draft and issued-quote calls DENIED with `document_not_issued`/`quote_never_materializes`. Frozen origin facts verified against the row: gross `3060.0000`, Net-30 due `2026-07-15`, `2.500000` early-discount by `2026-06-25`, control account `1200` (role-mapped), issue journal + document number. Replay converges to the same `open_item_id` with no new events; same-key replay returns the recorded receipt. |
| `partial_receipts_settle_open_item` | Two typed applications against one receipt settle the item (`OPEN → SETTLED`, `allocated 3060`/`open 0`/`residual 0`, settlement `EXHAUSTED`); each apply writes its `commercial_document_payments` row (`RECORDED`, `settlement_ref = "r-1#{item}"`). Applying on a settled item is refused; a receipt bound to party A refuses party B's item (`party_mismatch`). |
| `concurrent_allocations_linearize_without_drift` | 4 parallel applies of 800 against residual 3060: exactly 3 commit, 1 `INSUFFICIENT_RESIDUAL` recorded denial. Final `allocated_total=2400`/`open_amount=660`, exactly 3 APPLY events — no double-pay, no negative, no partial state. |
| `credit_note_applies_through_allocation` | Credit note issued through C02's `correct_document` (partial lines → CN gross `1888.0000`), applied through `allocation.apply` — no additional journal (the credit posted at issue). Over-application → `INSUFFICIENT_RESIDUAL`. Second CN (`1172.0000`) settles the item fully. |
| `write_off_posts_and_reversal_reopens` | `write_off` posts `DR 5000 / CR 1200` for the `2960` residual under the command's posting scope, moves item `WRITTEN_OFF`, closes out the WRITE_OFF settlement as EXHAUSTED. `allocation.reverse` appends the REVERSAL event, posts the mirrored journal (`DR 1200 / CR 5000`), and reopens the item exactly (`OPEN`, `allocated 100`/`open 2960`). Double-reversal refused. |
| `voided_document_closes_open_item` | Live-document close on residual refused; after `void_document`, `close` absorbs `2960` via a `VOID_ABSORB` settlement + APPLY event (`closed_command_id`, `close_kind = VOIDED`, terminal — its reversal is refused). |
| `dispute_promise_resolve_flow` | Dispute raises the `ar.dispute` WorkItem (`OPEN`, queue `collections`) and blocks `write_off` but not allocation; promise records `promised_date`+note; `resolve_dispute` clears the flag AND resolves the WorkItem in one commit. Detail read returns the full event spine `MATERIALIZED, DISPUTED, ALLOCATED, PROMISE_SET, DISPUTE_RESOLVED`. |
| `balance_matches_event_recomputation` | After apply/apply/reverse, the stored `allocated_total`/`open_amount` equal a raw SQL recomputation over `ar_allocation_events` — the derived figures cannot drift; the reversed payment row flips to `REVERSED` while the surviving one stays `RECORDED`. |
| `quote_conversion_is_bounded` | Issued quote → `convert` drafts one invoice (lines copied, `source_line_ref` provenance, `ASYNC` channel); a second conversion returns the same invoice (`created=false`, single `ar_document_conversions` row); draft quote refused; converted invoice issues through C02 and materializes its own open item. Detail-by-header + keyset list reads verified. |
| `voided_credit_cannot_apply` | Credit consumed `500` (settlement row exists) → `void_document` reverses its journal → the existing-source apply is refused (`credit_not_issued`) because apply takes the credit header `FOR UPDATE` and requires `ISSUED`; the prior `500` allocation is untouched (`open 2560`). |
| `cross_book_settlement_rejected` | An independent credit note issued in book B (`SECONDARY` provisioned via SQL — API-gated until E02) refuses to apply against a book-A item (`book_mismatch`); the denied attempt writes nothing (`open 3060` unchanged). |
| `zero_gross_invoice_materializes_as_noop` | Zero-gross invoice issues under C02; `materialize` returns `open_item_id: null`, no `ar_open_items` row, replay convergent — nothing to age, allocate, or settle. |
| `reversal_reopens_dispute_workitem` | Dispute → full receipt settles (WorkItem `RESOLVED`) → reversal reopens the item and raises a fresh `ar.dispute` task under the versioned dedupe key (`ar-dispute:{item}:{version}` — RESOLVED rows are terminal). |
| `list_cursor_survives_oversized_limit` | 206 open items (header + item rows cloned under the origin FK); `limit=500` clamps to 200, returns a full page **with** the next keyset cursor; page 2 drains the last 6. |

## Suite results (2026-10-02, `devin/c03-receivables`)

- `cargo test --test finance_receivables` (tests-container, Docker):
  **14 passed / 0 failed / 0 ignored**.
- `cargo test` full tests-container suite (all lanes incl. C03):
  **248 passed / 0 failed / 0 ignored**.
- `cargo test` apps/core (includes `tests/finance_receivables_shim.rs`):
  **195 passed / 0 failed / 0 ignored** — `#[path]`-include compiles the module
  byte-identical; `TENANT_DDL` sanity assert green.
- `cargo clippy --all-targets -- -D warnings` (apps/core): clean.
- `cargo clippy --all-targets -- -D warnings` (tests-container): clean.

## Concurrency model (verified by test 3)

- Lock order inside a command tx: settlement row `FOR UPDATE`, then target open
  items `FOR UPDATE` sorted by `open_item_id` — no cross-command lock-order
  cycles (period guards are taken earlier by `uow::execute` where declared).
- All residual checks run under the row locks in the same transaction; a loser
  sees `INSUFFICIENT_RESIDUAL` as a **recorded denial** (auditable) or a
  `RETRYABLE_CONFLICT` — never a partial write.
- `ar_allocation_events.reverses_allocation_id` carries a **partial UNIQUE
  index** (`WHERE reverses_allocation_id IS NOT NULL`) → each APPLY is
  reversible exactly once; a second reversal conflicts on natural identity.
- Item/settlement derived figures are `CHECK`-bound
  (`open_amount = original_amount − allocated_total`,
  `residual = declared_total − allocated_total`) — arithmetic drift is
  impossible at the storage layer, not just by convention.
- `ar_open_items` writes pass through `ar_open_item_guard` (terminal/transition
  matrix + frozen origin columns + derived-balance protection) — no code path,
  including this module's own, can flip lifecycle without a typed command's
  transition or write a raw balance.
