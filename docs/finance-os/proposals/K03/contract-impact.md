# K03 — Contract impact

## Capability mapping (§8.1 fixed vocabulary)

| Command | v1 capability |
|---|---|
| `recon.session.open` / `recon.session.close` / `recon.candidates.generate` / `recon.match.confirm` / `recon.match.reject` / `recon.match.commit` / `recon.line.ignore` / `recon.line.park` | `bank:match` |
| `recon.match.reverse` | `payment:reconcile` |
| `recon.adjustment.record` | `journal:adjust` |

All tokens already exist in `authorization::roles::capability` (P05
vocabulary) — no new capability names. `recon.match.reverse`
deliberately takes the money-side token (`payment:reconcile`, same as
C05's `payments.allocation.reverse`): undoing a committed match
reverses allocations through the settlements path, so it carries the
same authority requirement. `recon.adjustment.record` posts a
balancing journal, so `journal:adjust` — same as the ledger's
manual-journal authority.

## Scope (§8.2 perimeter)

`bank:match` / `payment:reconcile` / `journal:adjust` map onto the
existing `ledger:write` perimeter scope — no new scope names.

## Tables vs. the generic §11.3/§11.4/§12 primitives

The lane adds only RECONCILIATION-side tables. Money truth stays in
`payment_records` (+ its C05 event spines) and open-item truth stays
in the `ar_*`/`ap_*` spines — this lane never writes them; it reaches
money exclusively through the typed C05 commands inside `uow::execute`:

| §12 concept | K03 table |
|---|---|
| resumable session bound to account + window + balance assertions | `recon_sessions` (+ `recon_session_events` audit spine) |
| per-line resolution checkpoints (progress survives callers) | `recon_session_lines` |
| match proposal → operator confirm/reject → committed lifecycle | `recon_matches` (+ `recon_match_lines` pairing, `recon_match_events` spine) |
| balancing adjustment with its own evidence (never a silent plug) | `recon_adjustments` |

Structural uniqueness carries the dedupe invariants
(`recon_sessions_one_open`, `recon_matches (session_id, candidate_id)`,
`recon_matches_one_committed_link`, `recon_adjustments
(entity_id, bank_line_id, classification)`); the money-side dedupe is
inherited from C05 — produced payments claim
`(bank.statement_line, source_row_key)` in `payment_source_events`, so
re-runs dedupe independently of the caller's idempotency key.

## Error vocabulary (§8.3 — no new codes)

Reuses the frozen kernel vocabulary only (`error.rs` maps every domain
fault onto `vocab::*`, nothing outside it):

- `FORBIDDEN` — lifecycle/membership/authority faults:
  `session_already_open:{account}`, `session_closed:{id}`,
  `session_stale:{id}`, `session_reopen`, `session_entity_mismatch`,
  `session_requires_book_scope`, `session_signed_total`,
  `unresolved_lines:{n}`, `balance_tie_failed:{delta}`,
  `balance_tie_overflow`, `window_inverted`, `window_size`,
  `line_not_in_session:{id}`, `line_already_resolved:{res}`,
  `line_already_matched:{match}`, `line_wrong_account`,
  `match_not_proposed:{state}`, `match_not_confirmed:{state}`,
  `match_not_committed:{state}`, `match_not_rejectable:{state}`,
  `match_has_no_bank_lines`, `match_shape_unsupported`,
  `no_right_items`, `amount_tolerance`, `direction_mismatch:{detail}`,
  `payment_not_recorded`, `payment_wrong_book`, `payment_wrong_entity`,
  `payment_already_linked:{id}`, `link_direction_mismatch`,
  `link_currency_mismatch`, plus `capability:*` from the kernel gate.
- `RESOURCE_NOT_FOUND` — `session:{id}`, `match:{id}`, `line:{id}`,
  `account:{id}`, `payment:{id}`, `invoice:{id}`, `bill:{id}`.
- `IDEMPOTENCY_CONFLICT` — same identity, different recorded material
  (e.g. a replayed command key whose payload differs from the
  recorded envelope).
- `VERSION_CONFLICT` — fenced/optimistic write lost the race (session
  line, match row, adjustment claim); envelope
  `expected_version` mismatches also surface through the kernel.
- `PERIOD_CLOSED` — the posting date lands outside an open period
  (period guard verdict carried through verbatim).
- `INSUFFICIENT_RESIDUAL` — an unapplied residual cannot cover a
  proposed re-drive (inherited from the C05 lane semantics).
- `FEATURE_UNAVAILABLE` — `feature_unavailable:{feature}`: well-formed
  but unconfigured (bank account missing its ledger/clearing account,
  counterpart account not in the book's chart).
- `RETRYABLE_CONFLICT` — transient contention (`concurrent_open`,
  unique-claim races on `recon_sessions_one_open` / produced-payment
  claims); retry after the conflicting operation settles.
- `DEPENDENCY_UNAVAILABLE` — storage faults (`db:{err}`), engine
  failures, settlements/journal/workitem propagation.

## Money-flow boundary (§12 normative)

`recon.match.commit` produces money events only through C05's typed
commands (`payments.receipt.record` for CREDIT lines,
`payments.payment.record` for DEBIT lines; `unapplied.apply` when a
previously-recorded residual must re-drive onto new targets — e.g. a
reversed match's re-commit). The produced payment's provider source is
`(bank.statement_line, source_row_key)` — the bank line is the
external fact, so re-runs of the same line can never book a second
money event independent of the caller's request key. Match →
payment-record → allocation is one transaction inside `uow::execute`;
the session checkpoint, match stamps, payment, allocation, journal,
and audit events commit or roll back together.

`recon.match.reverse` is the only undo for a committed match: it
reverses each produced allocation through
`payments::reverse` (new facts — the payment stays `RECORDED`, its
amount parks as unapplied residual, the document reopens). Pre-commit
rejection stays free (REJECTED terminal, no money columns stamped).
