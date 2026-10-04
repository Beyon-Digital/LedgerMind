# C05 — Evidence

Real-Postgres proofs in `apps/core/tests-container/tests/finance_settlements.rs`
(testcontainers, `postgres:11-alpine` / PostgreSQL 11 — the tag
`Postgres::default()` resolves to in testcontainers-modules 0.12.1; same
byte-identical `settlements::ddl::TENANT_DDL` as the proposed migration
`m20261003_0000ALLOCATE_create_finance_settlements`). Every test drives the
public service functions through the real `uow::execute` — receipts,
idempotency keys, `SET LOCAL search_path`, capability gates — and asserts
against raw SQL on the settlements + AR/AP + kernel tables.

| Proof | What it shows |
|---|---|
| `ar_journey_receipts_dedupe_and_reopen` | §11.5 AR journey end to end: invoice `100.0000` + TEST_PROFILE tax `20.0000` (post journal `4000:0:100,2300:0:20,1200:120:0`) → `payments.receipt.record` 40 (DR bank / CR AR control) → receipt 80 re-using the same provider event lands as a REPLAY (`deduplicated=true`, same `payment_id` — `payment_source_events` claim, independent of the request key) → receipt 80 under a NEW key pays the remainder: `AR control` nets `0.0000`, item `SETTLED`, payment row `unapplied_amount=0`. `allocation.reverse` on one receipt appends REVERSAL + reclass journal `DR control / CR advance` → the item reopens `OPEN 80.0000` and the payment's unapplied balance restamps `80.0000`. |
| `ap_journey_payment_allocates` | Mirror AP journey: posted bill → `payments.payment.record` 1000 (DR AP control / CR bank `2100:1000:0,1000:0:1000`), item `SETTLED`, payment direction `OUT`, `ap_allocation_events` carries the APPLY. |
| `provider_event_dedupes_under_new_key` | Same `(provider, source_event_id)` under a fresh command key: second call returns the ORIGINAL payment (`deduplicated=true`) — the external transfer books exactly once no matter how many request keys re-import it. A mismatched `material_digest` on the same source id is a `DUPLICATE_CONFLICT`, never a silent merge. |
| `manual_receipt_flags_duplicate_review` | A receipt without provider identity that matches another manual receipt on party+amount inside ±3 days records normally AND files a `payments.duplicate_review` WorkItem (queue `collections`, `required=false`) — the ambiguous case is surfaced, not auto-merged. |
| `overpayment_lands_as_unapplied_cash` | 150 against a 120 invoice: journal splits `DR bank 150 / CR AR control 120 / CR customer advance 30`; the document's `open_amount` hits `0.0000` never negative; settlement residual `30.0000` is the first-class unapplied-cash balance; a later `payments.unapplied.apply` allocates it through the same locked path (`DR advance / CR control`, residual `0`, payment `unapplied_amount 0`). |
| `deposit_receipt_unapplied_then_apply` | A no-target receipt is a deposit — full `500.0000` parked unapplied (`500.0000|OPEN` on the settlement), then `unapplied.apply` releases `120.0000` into a new invoice leaving `380.0000`. |
| `refund_consumes_unapplied_residual` | `payments.refund.record` is a separate money-out event linked to the original RECEIPT: `DR customer advance / CR bank`, `linked_payment_id` set, the original's unapplied decreases by exactly the refund — residual arithmetic cannot go negative (`FORBIDDEN residual_cover_short` past the balance). |
| `chargeback_records_money_event_and_review` | Chargeback books the same linked money-out shape AND always files `payments.chargeback_review` WorkItem (queue `collections`, dedupe `st-chargeback:{payment_id}`). |
| `concurrent_unapplied_applies_linearize` | RaceGate (tokio Barrier): 4 racers each applying `800.0000` of a `2400.0000` deposit to a `3060.0000` item — commits+replays ≤ capacity, `INSUFFICIENT_RESIDUAL`/`RETRYABLE_CONFLICT` for the losers, final `open_amount = 660.0000` never negative — one residual cannot be spent twice. |
| `prepare_approve_release_sandbox_executes` | `payments.prepare` pins beneficiary revision + intent digest and opens the bound approval (capability spec, SoD). `payments.approve` (approver principal) stages the `external_effects` row `APPROVED` and moves the intent `APPROVED`. `payments.release` re-verifies the binding, consumes the approval, claims the effect under a fenced lease, executes the deterministic sandbox end-to-end — a real `payment_records` row lands (`provider_ref=sandbox:{intent_id}`), intent `RELEASED_SANDBOX`. A second release is a truthful `FORBIDDEN` (terminal lifecycle) with `payment_records` count still `1`. |
| `live_release_parks_disabled` | Same prepare/approve under `IntentConnector::Live`: release parks — intent `RELEASE_DISABLED`, approval consumed, the staged effect stays `APPROVED` (never claimed, never a provider call), and a `payments.release_disabled` WorkItem (queue `payables`) carries the truth. |
| `beneficiary_move_denies_release` | After approval, `advance_beneficiary_revision` on the vendor's beneficiary → `release` is denied `APPROVAL_STALE` (`beneficiary_moved`): the intent pinned the revision at prepare and re-verifies against the live chain. |
| `expired_approval_denies_release` | A negative-ttl approval (`ttl_secs: -60` — `expires_at` is a frozen column) is refused at the bind with `APPROVAL_STALE`/`approval_expired`. |

## Suite results (2026-10-03, `devin/c05-settlements`)

- `cd apps/core && CARGO_INCREMENTAL=0 cargo test` — **195 passed / 0 failed
  / 0 ignored** (the lane isn't wired into `mod.rs` until the controller
  registers it — this run proves the rest of the tree unchanged).
- `docker info` — Server 29.7.2 (`SKIP_DOCKER_TESTS` unset — nothing
  skipped).
- `CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml`
  (full suite, 34 test binaries incl. this lane) — **282 passed / 0 failed /
  0 ignored**; `finance_settlements` alone **13 passed / 0 failed /
  0 ignored**.
- `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings` (apps/core)
  — clean.
- `CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml
  --all-targets -- -D warnings` — clean.
- `finance_settlements` was re-run after the final lint fixes:
  **13 passed / 0 failed / 0 ignored**.

## Concurrency & safety model (verified above)

- Lock order inside a command tx: the settlement row is inserted/re-locked
  BEFORE the lane `allocations::apply` takes item `FOR UPDATE` locks in
  stable id order — same settlement-first direction as C03/C04, no
  cross-command cycles.
- `payment_source_events` claims happen under a unique
  `(entity_id, provider, source_event_id)` constraint — the domain dedupe
  is DB-enforced, not caller-key-dependent; a digest mismatch is a
  `DUPLICATE_CONFLICT`, not a merge.
- Event appends bump `event_seq` on the row itself (`UPDATE ... RETURNING`)
  inside the same tx — stale in-memory records can never collide on
  `(payment_id, seq)`.
- `payments.unapplied.apply` declares `CommandTarget{payment_records,
  payment_id, expected_version}` — envelope-level optimistic concurrency
  on top of the row CAS.
- Sandbox release claims the staged effect with a targeted fenced UPDATE
  `WHERE state='APPROVED'` — a second claimer cannot slip in; live release
  NEVER claims (parks truthfully).
