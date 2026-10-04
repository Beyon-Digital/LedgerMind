# C08 — Contract impact

## Capability mapping (§8.1 fixed vocabulary)

All six report entry points gate on the existing `party:read`
capability — the same capability sibling read paths use (handoff §12:
capabilities attach to the resolved execution context, not per-report
names). No new capability names, no new scope names: reports run under
the reader's existing `ledger:read` perimeter grant
(`require(ctx, PARTY_READ)` → `FORBIDDEN` + `capability:party:read`
on absence — proven by `sme_reports_require_capability`).

## Tables vs. the generic §11.3/§11.4 primitives

**Zero new tables, zero new writes.** The lane is a pure read-side
projection over the merged lanes' append-only truth:

| Report leg | Read set |
|---|---|
| Item residuals | `ar_open_items` / `ap_open_items` + `ar_/ap_allocation_events` (APPLY/REVERSAL spine — never `allocated_total`/`open_amount` derived columns as truth) |
| Settlement held | `ar_/ap_settlement_sources` + the same event spine + `payment_records` consume legs (REFUND/CHARGEBACK) + `settlement_corrections` void mirrors |
| Narrative references | `commercial_headers_v2` (void journals, doc numbers) — metadata only, never balance truth |
| GL leg | `book_journal_lines` grouped by `(account_id, currency)` under `book_id`, `accounting_date <= as_of` |
| Role resolution | `account_role_mappings` by `(book_id, account_role, currency, priority)` — never account-name inference (§11 invariant); `chart_of_accounts` supplies display numbers for already-typed ids |

## Error vocabulary (§8.3 — no new codes)

`SmeReportError` reuses the frozen taxonomy; every report error carries
`{code, reason, next_action}`:

| Code | Raised for |
|---|---|
| `FORBIDDEN` | `capability:party:read` absent; `cursor_malformed`; `cursor_report_mismatch` / `cursor_filter_mismatch` (a cursor minted for a different report or different filter set) |
| `NOT_FOUND` | nonexistent book/party in spec scope |
| `FEATURE_UNAVAILABLE` | report family disabled |
| `RETRYABLE_CONFLICT` | transient serialization replay |
| `DEPENDENCY_UNAVAILABLE` | storage/dependency failure (`db:…`, `snapshot_cutoff_decode`) |

Typed gaps are **not errors**: an unmapped `AccountRole` emits a
`TypedGap{role, scope, expected}` row inside the report's `gaps[]` and
the affected figure is omitted — never a substituted account (proven by
`sme_control_tie_out_unmapped_role_is_typed_gap`).

## Read contract (§11.2, §17.4, §20 — no new clauses)

- **Consistent snapshot**: each report pins `SET TRANSACTION ISOLATION
  LEVEL REPEATABLE READ, READ ONLY` before the binding check and
  captures `txid_current_snapshot()` + `clock_timestamp()` into
  `read_cutoff` (works on PG 11 — `pg_current_snapshot()` is 13+).
- **Keyset cursors**: opaque `CursorToken` (base64url, hand-rolled —
  the module stays serde-free) binding `{report, filter_fp, snapshot,
  last_key, offset_hint}`; the snapshot token lets page-N replays pin
  the SAME MVCC visibility in a fresh tx via system-column bounds.
- **Constant statement count**: a page is one paged SELECT (+1 row
  lookahead) plus one grouped totals pass — independent of page
  position; no `OFFSET`, no unbounded `SUM`, no checkpoint table.
- **Currency separation**: every row/total carries `currency`; folds
  group per currency and never sum across; functional equivalents come
  only from stored `functional_*` postings.

## MVCC replay bound — the one subtlety reviewers should check

Paged replays can't reuse the capture tx, so each table read binds the
token's `xmin:xmax:xip` replay in SQL. Three table classes get three
contracts (all in `snapshot.rs`):

- **Append-only tables** (allocation events, journals/lines,
  corrections, chart): an `xmax` stamp is a lock mark or a supersede,
  never a real delete — the bound keeps the row version iff **no
  newer same-PK version is visible at the snapshot** (`NOT EXISTS`
  arm). This is what keeps a `FOR UPDATE`-locked allocation event (the
  clawback path locks the apply it reverses) readable while still
  collapsing superseded versions.
- **Mutable fact tables** (`ar_/ap_open_items`,
  `ar_/ap_settlement_sources`, `payment_records`): never DELETEd but
  UPDATEd — and every report column on them is *insert-immutable*, so
  the replay reads the **current** row version plus an append-only
  WITNESS bound to the token (`journal_proof` — the issue/linked
  journal row; `event_proof` — an allocation event touching the row;
  `settlement_payment_proof` — payments→journals via `settlement_id`;
  `creation_effect_proof` — the `command_effects` rows of the row's
  `created_command_id`, written in the same commit as the row).
  A superseded version can never be resurrected under MVCC, so the
  witness is what makes replay deterministic: a row created
  post-snapshot (even backdated) has no snapshot-visible witness and
  stays excluded; a snapshot-era row updated or lock-marked afterwards
  still proves out with identical facts. Rows with no surviving
  witness drop conservatively — the report degrades, never invents.
  For settlement sources specifically the witness must prove the
  *settlement's* creation, not its document's: a note settlement's
  `journal_id` is the earlier issue journal (materialization may be
  lazy on first apply), so `creation_effect_proof` is the primary
  arm for both party and book settlement reads.
- **Deletable tables** (`commercial_headers_v2`,
  `account_role_mappings`): classic xmax arms — a lock-marked live row
  is conservatively dropped (never invented). `commercial_headers_v2`
  is also used as an *unbound pointer read* where it only carries a
  `void_journal_id` — the journal's own bound decides visibility.

Both bound forms are documented + justified in
`snapshot::visibility_bound`; the witness helpers in
`snapshot::{journal_proof,event_proof,settlement_payment_proof}`.
