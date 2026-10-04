# K03 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; nothing else in the lane
touches those files. The module compiles standalone today via the
`#[path]`-include shim inside
`apps/core/tests-container/tests/finance_reconciliation.rs` — identical
bytes to the post-wiring build (`super::` resolves under
`reconciliation::service`, `crate::` through the test's shim tree;
`crate::finance::reconciliation::engine` maps to the REAL merged K02
engine, `crate::finance::reconciliation::service` maps to the included
module itself).

## 1. `apps/core/src/finance/reconciliation/mod.rs`

```rust
pub mod service;
```

(add the line after the existing `pub mod engine;` — the module's own
`mod.rs` carries the doc-comment.)

## 2. `apps/core/migrations/tenant_template/` — allocate + register

Request: **tenant_template `000131`**. Migration package
`docs/finance-os/proposals/K03/migrations/m20261003_0000ALLOCATE_create_finance_reconciliation.{rs,sql}`
— rename `0000ALLOCATE` → the allocated revision, register the `mod` +
`Box::new(...)` lines next to the C05 `m20261003_000130` entries in
`apps/core/migrations/tenant_template/src/lib.rs`. The `.sql` is
byte-identical to
`apps/core/src/finance/reconciliation/service/migrations/tenant.sql`
(`include_str!`ed as `finance::reconciliation::service::ddl::TENANT_DDL`).

DDL is idempotent (`CREATE TABLE IF NOT EXISTS`, `CREATE OR REPLACE
FUNCTION`, `DROP TRIGGER IF EXISTS` + `CREATE TRIGGER`); VARCHAR+CHECK
vocab — no new enum types, no DO-block enums needed, no `CREATE INDEX
CONCURRENTLY`. Five guard functions follow the C03/C04/C05 conventions
(`row_version` +1 CAS, frozen identity, write-once stamps, typed state
edges); `recon_append_only` denies UPDATE/DELETE on the event spines and
`recon_match_lines`.

- `recon_session_guard` — `recon_sessions`: window/assertions frozen,
  conclusion + stale stamps write-once, status edges
  `OPEN → CLOSED → STALE`, `row_version` +1.
- `recon_session_line_guard` — `recon_session_lines`: membership frozen,
  `match_id`/`adjustment_id` write-once (cleared only on the reversal
  edge), resolution edges `PENDING → COMMITTED|IGNORED|PARKED|ADJUSTED`
  and `COMMITTED → PENDING` (reversal frees the line).
- `recon_match_guard` — `recon_matches`: proposal content frozen,
  lifecycle edges `PROPOSED → CONFIRMED|REJECTED|SUPERSEDED`,
  `CONFIRMED → COMMITTED|REJECTED|SUPERSEDED`, `COMMITTED → REVERSED`;
  produced/linked columns write-once on the commit edge; actor stamps
  write-once per transition.
- `recon_adjustment_guard` — `recon_adjustments`: identity
  `(entity_id, bank_line_id, classification)` frozen, journal +
  approval stamps write-once.
- `recon_stale_on_bank_line` — `AFTER INSERT` on
  `bank_statement_lines`: a line committed inside a CLOSED session's
  window flips the session to `STALE` and appends the `STALE_MARKED`
  audit event (seq allocation serialized via
  `pg_advisory_xact_lock(hashtextextended(session_id))`; the event id
  uses `public.uuid_generate_v4()` — schema-qualified because runtime
  `SET LOCAL search_path` carries no `public`).

Structural claims (all write-once, dedupe lives in the schema not the
code): `recon_sessions_one_open` partial unique index
`(bank_account_id) WHERE status = 'OPEN'` — one open session per
account; `recon_matches UNIQUE (session_id, candidate_id)` — the
identical re-emitted proposal is a no-op (REJECTED/REVERSED stays
terminal and dedupes rather than respawning);
`recon_matches_one_committed_link` partial unique
`WHERE linked_payment_id IS NOT NULL AND state = 'COMMITTED'` — one
committed link per payment; `recon_adjustments
UNIQUE (entity_id, bank_line_id, classification)` — one adjustment
explanation per line per classification.

No `global_catalog` migration is needed — the lane ships no
global-catalog DDL and uses only the merged P05 capability vocabulary.

## 3. Command dispatch table

| `command_type` | handler (service) | capability | posting scope | `CommandTarget` |
|---|---|---|---|---|
| `recon.session.open` | `service::open_session` | `bank:match` | — | — |
| `recon.session.close` | `service::close_session` | `bank:match` | — | `recon_sessions/{session_id}` + `expected_version` |
| `recon.candidates.generate` | `service::generate_candidates_command` | `bank:match` | — | `recon_sessions/{session_id}` |
| `recon.match.confirm` | `service::confirm_match` | `bank:match` | — | `recon_matches/{match_id}` + `expected_version` |
| `recon.match.reject` | `service::reject_match` | `bank:match` | — | `recon_matches/{match_id}` |
| `recon.match.commit` | `service::commit_match` | `bank:match` | book + date | `recon_matches/{match_id}` + `expected_version` |
| `recon.match.reverse` | `service::reverse_match` | `payment:reconcile` | book + date | `recon_matches/{match_id}` + `expected_version` |
| `recon.line.ignore` | `service::ignore_line` | `bank:match` | — | — |
| `recon.line.park` | `service::park_line` | `bank:match` | — | — |
| `recon.adjustment.record` | `service::record_adjustment` | `journal:adjust` | book + date | — |

Command-name constants live at
`finance::reconciliation::service::types::command` (`SESSION_OPEN`,
`SESSION_CLOSE`, `CANDIDATES_GENERATE`, `MATCH_CONFIRM`,
`MATCH_REJECT`, `MATCH_COMMIT`, `MATCH_REVERSE`, `LINE_IGNORE`,
`LINE_PARK`, `ADJUSTMENT_RECORD`). `contract_version` =
`types::CONTRACT_V1` (`1`).

Money-flow wiring note for the dispatcher: `recon.match.commit` and
`recon.adjustment.record` declare `envelope.posting` only when the
request supplies an `accounting_date` (otherwise the line's
value/booking date is used inside the tx — the period guard then has
nothing to pin at envelope level; callers should always send
`accounting_date`).

## 4. Capability vocabulary

All commands gate on merged P05 vocabulary — no new perimeter scopes:
`bank:match` (session lifecycle, candidate generation, match
propose→commit, line dispositions), `payment:reconcile` (committed-undo
reversal — it unwinds allocations through the settlements path),
`journal:adjust` (adjustment records — they post balancing journals).
`OWNER_SCOPES` covers all three.

## 5. Effect kinds staged by the module (uow `NewEffect.effect_kind`)

`RECON_SESSION`, `RECON_MATCH`, `RECON_ADJUSTMENT`, `PAYMENT_RECORD`,
`BOOK_JOURNAL`, `WORK_ITEM` — published per command as business ids +
effect rows; no new outbox machinery.

## 6. WorkItem queues + dedupe keys

| queue | dedupe_key | item_type | reason |
|---|---|---|---|
| `reconciliation` | `recon-park:{bank_line_id}` | `RECON_LINE_PARKED` | `recon.line.park` — operator-parked line awaiting adjudication (`available_actions`: `recon.line.requeue`, `recon.line.dismiss`) |

## 7. Deliberate semantics the dispatcher should know

- **Rejected/reversed re-proposal**: `UNIQUE (session_id,
  candidate_id)` means regenerating the identical candidate dedupes
  into the terminal row (result reports it under
  `already_persisted`) — a rejected or reversed pairing never silently
  respawns; the operator re-proposes with different content only.
- **Reversal money model**: undoing a COMMITTED match reverses each
  produced allocation through `payments::reverse` — the payment record
  stays `RECORDED` (the bank fact happened) and its amount parks as
  unapplied residual. Re-committing a fresh proposal on the same bank
  line re-drives the residual through the normal produce path; the
  `(bank.statement_line, source_row_key)` provider claim makes a second
  money event impossible (`deduplicated: true`).
- **Session close**: `PENDING == 0` over every attached member
  (committed, ignored-with-reason, adjusted, or parked-as-WorkItem)
  plus the balance tie `opening + Σ signed(direction) = asserted
  closing` computed over ALL members. A line landing inside the closed
  window later flips the session `STALE` (trigger, not app code).
- **Live membership**: in-window lines committed after `open` are
  attached by the next session command (`open`, `generate`, `close`)
  — progress is a checkpoint, not a snapshot.
- **Capability split**: `recon.match.reverse` intentionally maps to
  `payment:reconcile` (money-side authority), while everything else in
  the lane maps to `bank:match` — mirror the dispatch table exactly.
