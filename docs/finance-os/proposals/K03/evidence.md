# K03 — Evidence

Real-Postgres proofs in
`apps/core/tests-container/tests/finance_reconciliation.rs`
(testcontainers, `postgres:11-alpine` / PostgreSQL 11 — the tag
`Postgres::default()` resolves to in testcontainers-modules 0.12.1; same
byte-identical `service::ddl::TENANT_DDL` as the proposed migration
`m20261003_0000ALLOCATE_create_finance_reconciliation`). Every test
drives the public command functions through the real `uow::execute` —
typed envelopes, idempotency keys, `SET LOCAL search_path`, capability
gates, posting scope — and asserts against raw SQL on the
reconciliation + settlements + AR/AP + kernel tables. K02's real
`engine::generate` produces the candidate sets inside the proof path
(no stubbed engine).

| Proof | What it shows |
|---|---|
| `session_open_attaches_and_resumes` | `recon.session.open` binds account + statement window + opening/closing assertions; overlapping in-window committed bank lines attach live (membership `PENDING`, progress checkpointed `resolved=0/total=N`). A second open against the same account is denied (`one_open` claim). The session re-drives under a second caller with a different key — persisted progress is the resume point, not the request idempotency. |
| `match_commit_books_payment_and_allocates_in_one_tx` | Engine candidate → `recon.match.confirm` → `recon.match.commit` books the receipt + allocation + journal in one transaction: `payment_records` row claims `(bank.statement_line, source_row_key)` as its provider source, the AR invoice nets `0.0000`/`SETTLED`, `recon_matches` stamps `COMMITTED` + produced ids + actor stamps, session progress flips the line `COMMITTED` (`resolved` advances). Session + match event spines carry the narrative. |
| `reimport_same_statement_line_never_double_books` | Re-running commit for the same bank line under fresh command keys never books a second money event: `payment_records` count stays `1`, the second drive returns `deduplicated=true` with the ORIGINAL `payment_id` (provider-source claim is schema-level, independent of the caller's request idempotency key). Reversing the match then re-committing the same line still produces exactly one payment — the parked residual re-drives through `unapplied.apply` in the same tx. |
| `adjustment_posts_journal_with_evidence_and_dedupes` | `recon.adjustment.record` books the balancing difference through the normal posting path with its own evidence row — journal `DR bank-fees account / CR bank`, adjustment row frozen on `(entity_id, bank_line_id, classification)`; a second record for the same classification dedupes (`deduplicated=true`, same journal). Line resolution becomes `ADJUSTED` counting toward close. |
| `committed_match_undo_is_reversal_not_delete` | `recon.match.reverse` on a COMMITTED match produces new facts, never a delete: produced allocations reverse through `payments::reverse`, the AR item reopens `OPEN`, the payment stays `RECORDED` with the residual parked unapplied, match state `REVERSED` (terminal — confirm/reject/commit edges all denied), session line flips back `PENDING`, reversal stamps + `MATCH_REVERSED` event appended. |
| `reject_frees_line_before_commit` | Rejecting a CONFIRMED match before commit is free: line resolution returns `PENDING`, match `REJECTED` terminal, produced columns stay NULL, no money touched. Re-generating the identical candidate dedupes into the terminal row (`already_persisted`) — a rejected pairing never silently respawns. |
| `two_sessions_same_account_conflict` | RaceGate (tokio Barrier): two `recon.session.open` commands fired at the same instant against one bank account — exactly one wins, the loser lands `RETRYABLE_CONFLICT`/`FORBIDDEN` on the `recon_sessions_one_open` partial unique (sessions `OPEN = 1` asserted). And once a line is committed inside session A, a fresh session B on the same account cannot re-match it (the line's claim survives — B's confirm/commit path finds it already `COMMITTED`). |
| `close_out_ties_balances_and_resolves_all_lines` | After matching/ignoring/parking every member: `recon.session.close` verifies `PENDING == 0` AND `opening + Σ signed(direction) = closing` over all members → session `CLOSED` with write-once conclusion stamps + `SESSION_CLOSED` event. A second close dedupes byte-identically. |
| `close_refuses_when_balance_tie_fails` | Closing assertion off by any amount → `FORBIDDEN balance_tie_failed` (with the computed delta in the reason) and the session stays `OPEN`; a window with `PENDING > 0` fails `unresolved_lines` with the pending count. Neither failure path advances `row_version` past the attempt (envelope `expected_version` honoured). |
| `line_ignore_and_park_dispositions` | `recon.line.ignore` records the operator's reason (required, free-text) → resolution `IGNORED`. `recon.line.park` files a `RECON_LINE_PARKED` WorkItem in queue `reconciliation` (dedupe `recon-park:{bank_line_id}`) AND resolves the line `PARKED` — both count toward `PENDING == 0`, and parked lines carry their unresolved state out of the session instead of blocking it. |
| `idempotent_replay_is_byte_stable` | Re-sending `recon.session.open`, `recon.match.commit`, and `recon.session.close` under the SAME command keys returns the recorded outcomes — table snapshots (sessions, matches, payments, session lines, journals) identical before/after replay; command rows `DEDUPLICATED` not re-executed. |

## Suite results (2026-10-03, `devin/k03-recon-commit`)

- `cd apps/core && CARGO_INCREMENTAL=0 cargo test` — **195 passed /
  0 failed / 0 ignored** (the lane isn't wired into `mod.rs` until the
  controller registers it — this run proves the rest of the tree
  unchanged).
- `CARGO_INCREMENTAL=0 cargo test --manifest-path
  tests-container/Cargo.toml` (full suite, incl. this lane) —
  **304 passed / 0 failed / 0 ignored**; `finance_reconciliation`
  alone **11 passed / 0 failed / 0 ignored**.
- `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings`
  (apps/core) — clean.
- `CARGO_INCREMENTAL=0 cargo clippy --manifest-path
  tests-container/Cargo.toml --all-targets -- -D warnings` — clean.
- `finance_reconciliation` re-run after the final clippy fixes
  (`service.rs` → `api.rs` rename + needless-borrow cleanups):
  **11 passed / 0 failed / 0 ignored**.
- `cmp -s` — the proposal `.sql` is byte-identical to the shipped
  `service/migrations/tenant.sql` the tests execute.

## Concurrency & safety model (verified above)

- **Session exclusivity is schema-level**: partial unique
  `recon_sessions_one_open (bank_account_id) WHERE status='OPEN'`
  makes two concurrent opens exactly one winner — proven under
  RaceGate, not sleeps.
- **Non-duplicating money**: the produced payment claims
  `(bank.statement_line, source_row_key)` through C05's
  `payment_source_events` unique `(entity_id, provider,
  source_event_id)` — a re-run books zero new money events no matter
  how many request keys retry; a second COMMITTED match on one payment
  is blocked by `recon_matches_one_committed_link`.
- **Lock discipline**: session row `FOR UPDATE` first, then member
  lines in `bank_line_id` order, then match rows in `match_id` order,
  then C05 lanes in their own canonical order — same direction for
  every command, no cross-command cycles; `recon.session.close`'s
  envelope `CommandTarget{session_id, expected_version}` adds
  envelope-level optimistic concurrency.
- **Stale detection is trigger-level**: `recon_stale_bank_line`
  (`AFTER INSERT` on `bank_statement_lines`) flips `CLOSED → STALE`
  when a line lands inside a concluded window — audit event appended
  in the same tx; no polling.
- **Guard functions** (C03/C04/C05 conventions): `row_version` +1 CAS,
  frozen identity columns, write-once stamps, typed lifecycle edges
  (`PROPOSED→CONFIRMED→COMMITTED→REVERSED`, `OPEN→CLOSED→STALE`,
  `PENDING→{COMMITTED,IGNORED,PARKED,ADJUSTED}` + `COMMITTED→PENDING`
  reversal edge), append-only event spines.
- **Adjustments are journals, not plugs**: `recon.adjustment.record`
  posts the balancing difference through the normal posting path with
  its own evidence row — the difference is explained, never absorbed.
