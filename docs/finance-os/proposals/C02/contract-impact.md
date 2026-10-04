# C02 contract-impact — decisions needing contract-level ratification

Items where this package chose a convention the v1 contracts did not
spell out. Each is implemented; each needs the controller's stamp (or a
counter-proposal) before the API surface is locked.

## 1. Command-type vocabulary

`commercial.document_series.upsert`,
`commercial.document.{draft,update,discard,issue,void,correct,cancel_replace,fulfill}`
— nine operations. `correct` composes correction-draft + issue in ONE
command (§10.4 "corrections via … commands"); `cancel_replace`
composes void + replacement-draft + issue in one transaction, stamping
`corrected_by_header_id` in the void write.

## 2. Capability mapping (roles.rs has no dedicated void/series caps)

- `series upsert` → `policy:manage`
- `draft/update/discard` → `invoice:draft` | `bill:draft` by side
- `issue` → `invoice:issue` | `bill:post` by side
- `void` / `correct` / `cancel_replace` → `invoice:correct` |
  `bill:approve` by side
- `fulfill` → the side's draft capability

If the program wants a `document:void` capability added to
`roles.rs`'s vocabulary, that is a controller-owned registry edit —
the module reads capabilities only through `capability::*` constants.

## 3. Journal layout (§10.5 mapping)

- INVOICE: DR `AR_CONTROL` gross; CR per-account net (grouped by chart
  account, `BTreeMap` order); CR per (line, component) tax `OUTPUT`.
- CREDIT_NOTE: exact mirror (sign-flipped).
- BILL: DR per-account net; DR per (line, component) tax `INPUT`; CR
  `AP_CONTROL` gross.
- DEBIT_NOTE: mirror of BILL (buyer-side debit note reduces the
  payable — a payable-side *correction* decreases net obligations;
  documents this interpretation for the ledger-effects table).
- QUOTE: no journal (non-posting kind) — snapshot + number only.
- Control line is written even when gross is 0.0000 (explicit zero).
- Void journal = debit↔credit mirror of the issued journal loaded from
  `book_journal_lines` — the reversal is byte-exact, not recomputed.
- Tax lines carry `tax_snapshot` meta `{code, component, direction,
  base_amount, line_seq}` → projections write `tax_postings` keyed on
  the taxed line's `ordinal`.

## 4. Numbering semantics

- Scope key: `(entity_id, document_kind, series_id, fiscal_year_key)`.
  `fiscal_year_key` = covering `fiscal_period.fiscal_year_id` for
  `PER_FISCAL_YEAR` series, `"ALL"` for `CONTINUOUS`, `FY{yyyy}`
  fallback when the document has no book (quotes).
- Rendered number: `{prefix}{sequence_number}` — e.g. `INV-2026-1`.
- `numbering_scope` is stored but allocation behavior is uniform
  (strict row-lock allocation); RELAXED vs STRICT differentiation is a
  later package's batching decision — documented so the field isn't
  silently ignored.
- Voided/cancelled numbers are preserved on the header row (never
  reallocated); counters only advance.

## 5. Evidence snapshot

At issue the canonical document snapshot (full computed document +
versions + lines + tax components) is digested
(`snapshot_digest` = SHA-256 of canonical JSON) and registered through
`evidence::objects::record` with bucket `commercial-snapshots` and key
`commercial-documents/{header_id}/snapshot.json`. The *bytes* are the
media layer's (controller) upload path — this package registers the
object with the digest as checksum, so the citation chain is complete
even before media upload lands. If the program wants the snapshot
bytes physically uploaded by this kernel instead, that is a
controller-owned media-storage dependency to wire.

## 6. Approval binding

`requires_approval` on the resolved series triggers the P10 binding
check: the caller binds `approval_id` on the envelope; the bound
digest is the envelope with `approval_id` cleared, re-digested —
`verify_binding` + `consume_binding` in-tx (fail-closed). Applies to
issue, void, correct, cancel_replace.

## 7. Fulfillment semantics

`quantity_ordered` = Σ line quantities at issue. Fulfill commands move
`NOT_STARTED → PARTIAL → FULFILLED` (or `CANCELLED` for unstarted
deliveries); FULFILLED/CANCELLED are terminal. The axis is deliberately
separate from status — a voided document's fulfillment stays as-is.

## 8. Payment-schedule shape

One `commercial_document_schedules` row per issued posting document:
`due_date` = `accounting_date + payment_terms.due_days` (or explicit
`due_date`), `amount` = issued `gross_total`, early-discount pair
copied from terms. Installments (multi-row schedules from terms
templates) are a later package; the table already carries `seq`.

## 9. Draft-pinning of `series_id`

A draft may pin a series (`DraftSpec.series_id`); issue order is
`IssueSpec.series_id` > draft pin > single-active-series resolution
(zero or >1 candidates is an error, never a guess).
