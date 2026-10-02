# K01 contract impact

Lane `banking` / `banking-import`. Normative source: handoff §12.1–§12.2
+ §25 + `contracts/v1/{command-envelope,error-vocabulary,precision-and-rounding}.md`.
This note records every place the implementation fixed a semantic choice
the normative text left open, so the controller can adjudicate at
integration.

## Interpretations that became concrete

1. **"Source-row identity" = two-tier content digest.** `source_row_key`
   is `sha256` (namespace-truncated, same `digest.rs` discipline as P06/
   P11/C01) over one of two claims:
   - `entity:account:provider:{provider_ref}` when the row carries a
     provider reference (FITID/TxnId/check number — the institution's
     own id): dedupes ACROSS files — a second statement re-delivering
     the same provider row claims the same key and inserts nothing.
   - `entity:account:file:{source_sha256}:{row_index}` when it does
     not: dedupes within the same source bytes only — an anonymous row
     in a different file is a different row by definition.
   The claim is `bank_statement_lines UNIQUE(entity_id,
   source_row_key)` + `ON CONFLICT DO NOTHING RETURNING`; losing rows
   stay `DUPLICATE` on `bank_import_rows` — every staged row accounts
   for its own fate.

2. **"Ambiguous equal-value rows" = fingerprint-group, one-way flag.**
   `line_fingerprint` = `sha256(entity:account:fp:{booking_date}:
   {amount}:{currency}:{direction})` — deliberately no description/
   reference/payee: "equal value" means value identity, not text
   identity. A collision flags the WHOLE group `ambiguous = TRUE`
   (existing lines included — one UPDATE … RETURNING over the
   fingerprint index) and raises one deduped
   `bank.line.ambiguous` WorkItem whose `safe_parameters.line_ids`
   names every line and whose `source_version` is the group size (a
   third colliding import reopens the same item at a higher version).
   `banking_line_guard` makes `ambiguous` SET-ONLY — it can never be
   cleared by UPDATE, so adjudication is a K02 surface (a
   resolution/adjudication record), not a flag flip; the flag is a
   permanent "was ever ambiguous" mark until K02 designs its clear
   path. The contract impact: no K01 API or table deletes or merges a
   colliding row, and no UPDATE can pretend it never collided.

3. **Import identity = content hash, not filename.** `bank_imports`
   dedupe is `UNIQUE(entity_id, bank_account_id, source_sha256)` over
   the raw bytes — `source_name` is display only. Identical bytes
   re-staged under a different parser/mapping/kind deny
   `IDEMPOTENCY_CONFLICT` (material-equality check on the claim) —
   the system never parses the same bytes two ways. Two different
   files that happen to share a name produce two imports; the
   filename never participates in identity.

4. **Parser pinning is part of the claim.** `parser_name` +
   `parser_version` + `mapping` are stored on the import row and
   frozen by `banking_import_guard` — provenance of HOW the bytes were
   read is immutable. The adapter table is closed
   (`csv:1`, `ofx:1` = SGML covering QFX, `ofx:2` = XML); an
   unregistered `(name, version)` denies `FORBIDDEN
   unknown_parser:…` at stage time — adding a parser is a code change,
   never runtime discovery. `source_kind` (CSV/OFX/QFX) must agree
   with the pinned parser (QFX routes to `ofx:1`); disagreement
   denies rather than guesses.

5. **"Explicit mapping" = caller-declared, validated, never inferred.**
   The CSV adapter requires a `mapping` object: `delimiter` (one
   char), `has_header`, `columns.{booking_date,value_date,amount,
   debit,credit,currency,description,payee,reference,provider_ref}`,
   `amount_mode` (SINGLE with `sign_rule.negative_is_debit`, or
   SPLIT debit/credit pair), `currency_default`, `encoding`
   (`utf-8` only — anything else denies `mapping.encoding_unsupported`),
   `timezone` (recorded as an assumption, not applied — all dates
   stored naive). Header columns the mapping does not bind land in
   `unmapped_fields` + `unmapped_column:*` assumptions — visible, not
   dropped. Bound-but-absent columns land in `missing_bound:*`. OFX/
   QFX carry no mapping (grammar-derived) and record `encoding`,
   `currency_source:CURDEF`, `sign_source:TRNAMT`, and
   `trntype_conflict:*` assumptions.

6. **Malformed = a staged row with `parse_error`, not a rejection.**
   Rows failing field parse stay in `bank_import_rows` with
   `status = MALFORMED`, the specific error, and a bounded `raw`
   capture (16KiB JSONB cap, then `{"truncated":true,"bytes":N,
   "head":…}`) — plus a deduped `bank.import.row_malformed` WorkItem
   per `(import_id, row_index)`. Parse continues past bad rows; an
   all-malformed file still reaches `COMMITTED` with zero lines —
   the stats say why, nothing vanished.

7. **Commit is one batch command; parse and commit never share a
   receipt.** `run_imports_once` drives each claimed job through TWO
   `uow::execute` calls (`banking.import.parse` then
   `banking.import.commit`, distinct command keys
   `banking-import-parse:{import}` / `banking-import-commit:{import}`) — each gets
   its own receipt, effects and `parsed_command_id` /
   `committed_command_id` cite on the import row. Commit requires
   `status = 'PARSED'` (`FORBIDDEN import_not_parsed` otherwise) and
   flips the import to `COMMITTED` in the same transaction that
   writes the lines — no intermediate state is observable.

8. **Import ≠ posting is structural, not procedural.** The only
   mutation surface commit touches is `bank_statement_lines`
   (`recon_status = 'QUEUED'`) + `bank_import_rows.status` +
   `bank_imports` bookkeeping + WorkItems. `posting_role` on
   `bank_accounts` merely NAMES the account's later role
   (`LEDGER`/`CLEARING`) for K02/K03 — it is data, not an action. A
   suite test drives a full import and asserts `book_journals`
   remains empty.

9. **WorkItem dedupe keys are deterministic, never per-occurrence.**
   `bank-malformed:{import}:{row}`, `bank-unmapped:{import}`,
   `bank-ambiguous:{account}:{fingerprint}` — re-running the pipeline
   re-dedupes onto the same WorkItem (newer `source_version` reopens
   it per P10 semantics) rather than spamming a second item. Queue
   `banking`, actions `acknowledge`/`resolve`/`escalate`.

10. **Bounds are enforced, not advisory.** `MAX_CONTENT_BYTES` = 4MiB
    (stage-time `FORBIDDEN`), `MAX_MAPPING_BYTES` = 16KiB,
    `MAX_ROWS_PER_IMPORT` = 65536, `MAX_ROW_JSON_BYTES` = 16KiB,
    `MAX_KEY_LEN`/`MAX_NAME_LEN` = 255, `MAX_REF_LEN` = 64 — every
    bound denies through the frozen vocabulary (`FORBIDDEN` /
    `INVALID_ARGUMENT`) with a named reason, never truncates silently
    (the single truncation — staged `raw` — is itself marked
    `truncated: true`).
