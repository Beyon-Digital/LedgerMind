# India GST returns from the books and the AI tax operator (roadmap Phase 5e + 5f)

Scope: gap C4 (returns are not derived from the books) and gap B9 (no tax-specific AI work), as stated for Phase 5e and 5f in [the roadmap](../../../docs/roadmap/2026-11-ai-run-suite.md) (lines 195-196). Governing decisions: [ADR-0011](../../../docs/finance-os/adr/0011-policy-bounded-ai-autonomy.md) (policy-bounded AI, floor rules) and [ADR-0012](../../../docs/finance-os/adr/0012-shared-design-system-migration.md) (shared design specification). Continues [gst-return-workspace](../gst-return-workspace/requirements.md) (the client-entry working-paper lane and its GSTR-2B matching, section and offline-CSV rules) and [tax-runtime-packs](../tax-runtime-packs/requirements.md) (runtime packs, one setup path). Phase 5f reuses the 2c trigger lane designed in [ai-operator/design-2cde.md](../ai-operator/design-2cde.md) sections 2c-2, 2c-3, 2c-4 and 2c-7.

Constraints that bind every requirement:

- Money is exact `Decimal` over `NUMERIC(28,4)`, travels as decimal text, and is rendered only through `render::format_money` (`apps/core/src/render`). No binary float anywhere, including JSON parsing of a GSTR-2B file.
- Every write goes through `uow::execute` (`apps/core/src/finance/commands/uow.rs:339`): receipt, idempotency key, audit before effect. Tenant isolation through `db::routing`.
- Append-only history: prepared returns, statements, reviews, filings and settlements are never updated or deleted. Posted documents and journals are never rewritten; a correction is a new forward record (a reversal journal, a later period, or a new version).
- Every AI-originated write passes `act_gate` with the workspace policy. Marking a return filed always needs a person (`act_gate::is_floor_operation`, `apps/core/src/finance/copilot/act_gate.rs:120-127`). An AI call can never edit policy, decide an approval or register or activate an automation (`act_gate::excluded_reason`, `act_gate.rs:104-116`).
- Prepare and export only: no GSP or filing partner, no portal API, no authority submission, no live payment release, no bank feed. `filing_available` stays `false`.
- India first: the in-gst runtime pack (`apps/core/src/tax/packs/in-gst.json`) and its registration. Nothing here is offered for another country.
- The golden parity suite and `tests-container/tests/schema_diff.rs` stay green; new tables arrive only as new tenant-template migrations and are appended to the schema_diff extra-table list (`schema_diff.rs:132-150`). No financial `/api/v1` route is added. `apps/core/src/api/v2/ops.rs` is generated and is not edited: new commands and reads are listed in `api/v2/tax.rs` `OPS`/`READS` (`tax.rs:18-37`), which `api/v2/meta.rs:97,108` and `api/v2/reach_coverage.rs:20` already chain.

## Glossary

- **Registration**: the active `tenant_tax_registrations` row for pack `in-gst`, jurisdiction `IN` (`m20260927_000108_tax_registrations.rs:28-42`); `registration_number` is the business's GSTIN. One per tenant today (UNIQUE `(pack_id, jurisdiction)`).
- **Return form**: `GSTR1` (outward supplies) or `GSTR3B` (summary and tax payment).
- **Filing frequency**: `MONTHLY` or `QUARTERLY` (the QRMP scheme), chosen per registration from an effective period onward.
- **Tax period**: a month `YYYY-MM` (monthly) or a quarter `YYYY-Qn` (quarterly, Indian financial-year quarters April-June = Q1).
- **Filing calendar**: the derived list of (registration, form, tax period, statutory due date) computed from pack data and the filing frequency.
- **Book document**: a `commercial_headers_v2` row of kind `INVOICE`, `CREDIT_NOTE`, `BILL` or `DEBIT_NOTE` in status `ISSUED` or `VOID`, with its `commercial_lines_v2` and `commercial_line_taxes` rows (`m20261002_000125_create_commercial_documents_v2.sql:309,406,455`). `QUOTE` and `DRAFT` documents are never book documents.
- **Combined rate**: for one document line, the sum of the `rate` of its `commercial_line_taxes` component rows (so an intra-state 18% line, CGST 9 + SGST 9, and an inter-state 18% line, IGST 18, both have combined rate 18).
- **Book record**: one `GstRecord`-shaped row (`apps/core/src/tax/gst.rs:35-80`, which carries a single `tax_rate`, `gst.rs:66`) derived from one (book document, combined rate) pair, with its source `header_id`, `row_version` and `snapshot_digest`. A document with lines at two combined rates gives two book records that share the document's number, date and invoice value.
- **Supplier reference**: the supplier's own invoice or note number and date for an inward document. For a `BILL` it is the `ap_bills.vendor_reference` and `vendor_invoice_date` of the payables intake row bound to the document, which the row's guard fixes up to case and surrounding spaces (`m20261002_000128_create_finance_ap_lifecycle_v2.sql:14-25, 65, 264-283`), or a person's recorded review decision when no intake row exists. A book document's own `document_number` is never a supplier reference.
- **Books fingerprint**: a SHA-256 over the sorted identities and versions of every input to a prepared return (book documents, tax-bearing journals of the period, statement version, review decisions, prior filings and settlements, pack version, preparation builder version).
- **Read-time condition**: a condition that depends on today's date or on the current books (period ended, due date passed, `stale`). It is computed on every read and export and is never stored in a prepared version.
- **Prepared return**: an immutable, versioned computation of one return form for one registration and tax period, with its sections, exceptions and liability computation.
- **Exception**: a named, deterministic finding on a prepared return. A **blocking** exception prevents export; a **warning** does not.
- **GSTR-2B statement**: the recipient's auto-drafted input-credit statement for a period, imported from the GSTN JSON file.
- **Liability computation**: output tax per head (IGST, CGST, SGST/UTGST, cess), input credit available per head, the statutory set-off of credit against liability, and the cash payable per head.
- **Filing record**: a person's statement that a return was filed on the portal, with its acknowledgment reference number (ARN), filing date and evidence.
- **Settlement**: the journal that records tax paid and credit set off for a filed GSTR-3B.
- **AI tax operator**: an `agent_automations` row of action kind `AGENT_RUN` and trigger `TAX_RETURN_PREP` (2c-3), whose daily pass raises reminders, submits due preparations through `act_gate` under the workspace policy, and starts a model run with read-only tools that explains the exceptions.
- **Needs you**: the review queue (`workflow` work items, queue `review`) that the Tasks page and, from Phase 3, Home's "Needs you" list read.

## 1. Filing preferences, tax periods and the filing calendar (C5: tax periods and a filing calendar)

1.1 WHEN a holder of `entity:manage` with scope `tax:write` saves filing preferences for an in-gst registration THEN the system SHALL append a new preferences revision (frequency `MONTHLY` or `QUARTERLY`, effective from a tax period) through `uow::execute`, and SHALL NOT change any period that already has a filing record.

1.2 WHEN no filing preferences exist for a registration THEN the frequency SHALL be treated as `MONTHLY` and the calendar SHALL say so.

1.3 WHEN the filing calendar is read for a date range THEN the system SHALL return, for each active in-gst registration, every (form, tax period) whose period overlaps the range, with: period start and end, statutory due date, status (`NOT_DUE`, `DUE_SOON`, `DUE_TODAY`, `OVERDUE`, `PREPARED`, `FILED`, `SETTLED`), the latest prepared version, and the filing record if any.

1.4 Statutory due-date rules SHALL be pack data: `RETURN_FORM` config rows of the in-gst runtime pack (`finance/extensions/types.rs:177-198`), effective-dated, one row per form and frequency, naming the due day of the month after the period and, for quarterly GSTR-3B, the due day per state group keyed by the two-digit state code of the GSTIN. A change of rule SHALL arrive as a new pack version, never as a code change.

1.5 Due dates and "today" SHALL be computed as dates in `Asia/Kolkata` for the in-gst pack, never as UTC instants.

1.6 WHEN the pack has no `RETURN_FORM` row for a form, frequency or date THEN the calendar SHALL show that period with status `NOT_DUE` and the reason `due_rule_missing`, and SHALL NOT invent a date.

1.7 The in-gst pack manifest SHALL declare a capability at level `RETURN_PREPARATION` (`finance/extensions/types.rs:66-77`) in addition to its `CALCULATION_SUPPORT` capability (`tax/store.rs:310-313`). It SHALL never declare `SUBMISSION_ADAPTER` or `OFFICIAL_SUBMISSION`.

## 2. Records from the books (C4: build GstRecords from issued documents)

2.1 WHEN a return is prepared for a registration and tax period THEN its outward records SHALL be built only from book documents of kind `INVOICE` and `CREDIT_NOTE`, and its inward records only from `BILL` and `DEBIT_NOTE`, of the caller's entity. No client-typed record SHALL enter a books-derived return.

2.2 A document SHALL belong to the tax period that contains its basis date: `issue_date` for `INVOICE` and `CREDIT_NOTE`; `accounting_date` for `BILL` and `DEBIT_NOTE`. (Owner decision 1.)

2.3 WHEN a document was voided before the return is prepared THEN it SHALL NOT contribute to any section, SHALL be counted as cancelled in the document summary of its series, and SHALL be listed.

2.3a WHEN a document is voided after its period was marked filed THEN the filed return SHALL stay unchanged, and the prepared return of the open period that contains the void's journal date SHALL carry the exception `voided_after_filing` naming it, with severity blocking until a person records the review decision acknowledging it, and warning afterwards. After acknowledgment: an outward document's output tax SHALL stay as reported (no reduction of liability without a credit note or an amendment, which are deferred); an inward document's claimed input credit SHALL be reversed in that GSTR-3B as a credit reversal, raising cash payable. The ledger difference this leaves SHALL appear as a named reconciling item of the tie-out (requirement 4.4). (Owner decision 23.)

2.4 WHEN a document whose basis date falls in a period that is already marked filed is issued after that filing THEN it SHALL be included in the earliest open period's return with the warning `reported_late`, and the filed return SHALL stay unchanged. (Owner decision 2.)

2.5 WHEN a book record is built THEN its taxable value and tax components SHALL be the document's frozen line values and `commercial_line_taxes` rows (net per line, tax per component), summed exactly per (document, combined rate), with component names mapped to IGST, CGST or SGST/UTGST. Records SHALL be grouped by combined rate, never by a component's own rate. An intra-state line whose CGST and SGST rates differ SHALL raise the blocking exception `tax_component_mismatch`. A credit note or debit note SHALL reverse its section values. No amount SHALL be recomputed from a rate.

2.5a A component that is not IGST, CGST or SGST/UTGST (including cess, which the in-gst pack does not define: its components are only CGST, SGST and IGST and its account roles only `CGST_PAYABLE`, `SGST_PAYABLE`, `IGST_PAYABLE`, `in-gst.json:9-13`) SHALL raise the blocking exception `tax_component_unknown`. Exports SHALL report cess as zero. (Owner decision 26.)

2.6 WHEN a fact the return needs (place of supply, counterparty GSTIN, tax treatment, HSN/SAC, supply classification) is stamped on the document by Phase 5c determination THEN the stamped value SHALL be used. WHEN it is not stamped THEN the system SHALL derive it from the current party and item records (GSTIN state code; else shipping, billing or registered address region through `master_data::validate::state_code_for_region`, `validate.rs:153`; item `catalog_items.hsn_sac`), SHALL freeze the derived value in the prepared version, and SHALL raise the warning `derived_not_stamped` for that document. A fact that cannot be determined SHALL raise a blocking exception for that document.

2.7 Every in-scope book document SHALL appear in a prepared return: either each of its book records in exactly one return section, or the whole document in the exceptions list with its reason (a document with any blocking exception contributes no record to any section). Every line of the document SHALL be in exactly one of its book records. A document SHALL never be silently omitted.

2.8 WHEN a document's tax lines do not belong to the in-gst registration (no tax code, a code of another pack, or mixed IGST with CGST/SGST on one document) THEN the document SHALL raise a blocking exception and contribute to no section.

2.9 WHEN a document's currency is not INR THEN it SHALL raise the blocking exception `foreign_currency_valuation` and contribute to no section. (Owner decision 20.)

2.10 WHEN outward documents are classified THEN the system SHALL reuse the supported section rules of the existing review engine (`tax/gst/review.rs:275-368`): B2B, B2CL (period-dependent threshold), B2CS, export and SEZ with and without payment, nil-rated, exempt and non-GST, and registered credit notes. A zero-rate line whose nil, exempt or non-GST nature is not known from the item's tax category or a recorded review decision SHALL raise a blocking exception.

2.11 The GSTR-1 preparation SHALL also produce the HSN summary (grouped by HSN/SAC, rate and unit quantity code, split B2B and B2C) and the document summary (per document series: first and last number, total issued, cancelled), both derived from the books. A line with no HSN/SAC SHALL raise the blocking exception `hsn_missing`.

## 3. GSTR-2B import and purchase reconciliation (C4: parse the GSTR-2B JSON and reconcile purchases)

3.1 WHEN a person imports a GSTR-2B JSON file that is in the media vault THEN the server SHALL parse it, keep every numeric value as its exact decimal text (no binary float at any point), and append a statement version for (registration, period) linked to the file's evidence object.

3.2 The parser SHALL read the recognized invoice and credit/debit-note tables (B2B invoices and B2B credit/debit notes) with supplier GSTIN, document number, date, type, taxable value, IGST, CGST, SGST and cess, the input-credit availability flag and the reverse-charge flag, using only the field names pinned in the in-gst pack from the official GSTN GSTR-2B JSON specification. A row missing a pinned money field SHALL refuse the import with `gstr2b_fields_unknown`; a missing field SHALL never be read as zero. Every other non-empty table SHALL be named in `unsupported_tables` and SHALL keep the statement `complete = false`.

3.3 WHEN the file's recipient GSTIN differs from the registration's GSTIN, or its return period differs from the requested period, or a value has more than four fractional digits, or is negative where the table forbids it, or the file exceeds the size or row bound THEN the import SHALL be refused with a named reason and nothing SHALL be stored.

3.4 WHEN purchases are reconciled THEN each statement row SHALL match at most one inward book record and each inward book record at most one statement row. A match SHALL require equal supplier GSTIN, normalized supplier reference number, supplier reference date, document type, reverse-charge flag and every tax component (the rules of `gst-return-workspace` requirement 6.2). The pairing of types SHALL be: a statement B2B invoice or a supplier debit note with a `BILL`; a supplier credit note with a `DEBIT_NOTE` (the buyer's correction of a bill, `finance/commercial/documents/types.rs:89-95`) linked to it by a person's review decision. Outcomes SHALL be `MATCHED`, `AMOUNT_MISMATCH`, `IN_BOOKS_NOT_IN_2B`, `IN_2B_NOT_IN_BOOKS` and `ITC_NOT_AVAILABLE`.

3.4a WHEN a `BILL` has no supplier reference (no payables intake row and no recorded review decision) THEN it SHALL raise the warning `supplier_reference_missing`, SHALL have outcome `IN_BOOKS_NOT_IN_2B`, and SHALL claim no input credit. A person MAY record a supplier reference for such a bill as a review decision (requirement 4.5); an intake row's reference SHALL take precedence and SHALL never be overridden. (Owner decision 22.)

3.4b WHEN a book `DEBIT_NOTE` or a statement supplier credit note is not linked to its counterpart THEN each SHALL still reduce input credit available (a book debit note by its tax, a statement credit note by its tax), and each SHALL raise the warning `credit_note_unlinked`. Linking the two by a review decision SHALL make them reduce credit once. (Owner decision 22.)

3.5 A match SHALL never establish input credit by itself. Input credit SHALL be claimed for an inward document only when it is `MATCHED`, its statement row says credit is available, it is not reverse charge, and a person has recorded the period's input-credit attestation (requirement 4.5) without excluding that document. (Owner decision 4.)

3.6 WHEN no statement is imported for a GSTR-3B period THEN the prepared GSTR-3B SHALL claim no input credit and SHALL raise the blocking exception `gstr2b_missing`, unless a person has recorded the review decision "claim no input credit this period", which turns it into a warning.

## 4. Prepared returns and exceptions

4.1 WHEN a caller holding `report:export` with scope `tax:write` (a person on the perimeter, or the AI tax operator's pass through `act_gate`, requirement 10.3) requests preparation of a form for a registration and period THEN the system SHALL compute the return from the books, the latest statement version and the latest review decisions, and append a prepared version with its sections, exceptions, liability computation (GSTR-3B), ledger tie-out, builder version and books fingerprint, under an entity lock and `expected_version`. (Owner decision 9.)

4.2 WHEN the books fingerprint equals the fingerprint of the latest prepared version THEN preparation SHALL append nothing and SHALL return the existing version. The fingerprint SHALL include every stored input of the version: book documents and their versions, the set of tax-bearing journal lines whose journal date lies in the period, the statement version, the review revision, prior filings and settlements that the version reads, the pack and preferences versions, and the preparation builder version. A change to what preparation computes SHALL change the builder version.

4.3 WHEN a prepared version is read THEN the read SHALL also report whether the current books fingerprint differs (`stale: true`) without changing the stored version.

4.4 Every prepared version SHALL include a signed ledger tie-out. Signed tax SHALL be credit minus debit for direction `OUTPUT` and debit minus credit for direction `INPUT`, so credit notes, debit notes and void journals subtract. Two checks SHALL hold exactly at four decimals per direction and component: (a) for each included document, the signed tax snapshots of its issue journal (and of its void journal when it was voided) equal the document's signed record values; (b) the signed sum of every tax snapshot in the entity's book whose journal line date (`book_journal_lines.accounting_date`) lies in the period equals the version's per-head totals plus the version's named reconciling items (late documents, voids of documents reported in other periods, documents whose issue date and journal date fall in different periods). WHEN either check fails, or WHEN a tax snapshot in the period does not come from a book document's issue or void journal (for example a manual `journal.post` with tax metadata) THEN the version SHALL raise the blocking exception `ledger_tieout` naming the difference. `tax::service::tax_report` (`tax/service.rs:594-713`) is unsigned and filters by `posted_at`, so it is not the oracle; the tie-out SHALL equal it only for a period with no credit note, debit note or void. (Owner decision 25.)

4.5 WHEN a person records review decisions on a period (sales complete, purchases complete, input-credit attestation of the eight conditions with any excluded documents, "claim no input credit this period", a per-document outward treatment, an opening credit balance, acceptance of export rounding, a supplier reference for a bill without an intake row, a link between a book debit note and a statement credit note, acknowledgment of a void after filing) THEN each decision SHALL be appended as a review revision with the reviewer, and SHALL apply to the next prepared version. Review decisions SHALL require a person's direct call (requirement 12.5).

4.6 A prepared version SHALL report `ready_to_export` true only when: the registration GSTIN is valid by `tax::gst::valid_gstin` (`gst.rs:144`); the period has ended (Asia/Kolkata); the version is the latest for its period and is not `stale`; sales and purchases completeness are recorded; there is no blocking exception; rounding acceptance is recorded when the rounding schedule is non-empty; and the pack's `RETURN_PREPARATION` capability is active. "Period ended" and "not stale" SHALL be read-time conditions, evaluated on each read and export and never stored. `filing_available` and `ready_to_file` SHALL always be `false`.

4.7 WHEN a period has no book document and a person has recorded sales and purchases completeness THEN the prepared version SHALL be a nil return. Without those records an empty period SHALL NOT be presented as nil (the rule of `gst.rs:335-336`).

4.8 Exceptions SHALL have stable codes, a severity, the document or statement row they name, and a plain-language message. The stored exception list SHALL be a deterministic function of the fingerprint's inputs; date-dependent findings (`due_date_passed`, period not ended) SHALL be read-time conditions reported beside it and never stored.

4.9 A prepared version SHALL hold at most 10,000 outward and 10,000 inward documents; a larger period SHALL be refused with `period_too_large`. (Owner decision 17.)

## 5. Export in portal format (C4: export GSTR-1 and GSTR-3B in portal format)

5.1 WHEN a prepared version is `ready_to_export` THEN the system SHALL offer, as a read, the GSTR-1 file in the GSTN offline-upload JSON format and the GSTR-3B file in the GSTN offline-utility JSON format, plus a printable GSTR-3B worksheet laid out by portal table, and the existing offline-tool CSV files for GSTR-1 (`review::offline_export`, `review.rs:1082`).

5.2 The JSON field names and structure SHALL follow the official GSTN schema version pinned in the in-gst pack as `RETURN_FORM` data with its source URL and SHA-256 (the provenance pattern of `official-offline-export.md`). An export SHALL name the schema version it follows.

5.3 WHEN a version is not `ready_to_export` (including when it is `stale`) THEN the export read SHALL refuse with the list of blocking exceptions and failed read-time conditions, and SHALL NOT return a partial file.

5.4 An export SHALL be a pure function of the stored version: whenever a version is exportable, exporting it SHALL produce the same bytes every time.

5.5 Internal values stay exact at four decimals. WHEN the export format needs two decimals THEN each reported row value SHALL be rounded half-up to two decimals, every row whose value changed SHALL be listed in a rounding schedule with the exact and the rounded value, and the schedule's total SHALL equal the difference between the exact and the exported totals. Rounding SHALL never alter a recorded amount. WHEN a person has not recorded acceptance of the rounding schedule for the version and the schedule is non-empty THEN `ready_to_export` SHALL be false. (Owner decision 3.)

5.6 Every text field copied into an export (names, document numbers, supplier references) SHALL be refused when it starts with a spreadsheet formula prefix (`=`, `+`, `-`, `@`, tab, carriage return), the check the existing exporter applies to the receiver name (`tax/gst/review.rs:1006-1008`), now applied to every text field.

5.7 Money in a JSON export SHALL be written as a JSON number token produced from the exact `Decimal` text after rounding. No money value SHALL pass through `f64`, `f32` or `serde_json::Number::from_f64` at any point, and an exported file SHALL re-parse, through the same quote-the-numbers scan as the GSTR-2B parser, to exactly the scheduled decimal texts.

## 6. Liability computation (C5: liability computation)

6.1 WHEN a GSTR-3B is prepared THEN the system SHALL compute, per head (IGST, CGST, SGST/UTGST): output tax from the period's outward sections; input credit available from requirement 3.5, less credit reversals (requirements 2.3a and 3.4b); and the opening credit balance. The opening balance SHALL be the closing carry-forward stored on the live settlement of the immediately preceding GSTR-3B period when one exists; otherwise the balance a person recorded for this period (requirement 4.5); otherwise zero with the warning `opening_credit_unknown`. WHEN both a carried and a recorded balance exist and differ THEN the smaller per head SHALL be used and the warning `opening_credit_differs` raised. (Owner decision 5.) Cess is not a head this phase (requirement 2.5a).

6.2 The set-off SHALL obey the statutory order: IGST credit is used first against IGST, then against CGST and SGST/UTGST, and is fully used before any CGST or SGST/UTGST credit is used; CGST credit is used against CGST and then IGST, never against SGST/UTGST; SGST/UTGST credit against SGST/UTGST and then IGST, never against CGST. Within those rules the allocation SHALL minimise total cash payable, with ties broken by applying IGST credit to CGST before SGST/UTGST. (Owner decision 6.)

6.3 Tax payable under reverse charge SHALL be paid in cash and SHALL never be set off against credit. Until Phase 5d records reverse-charge liability, a reverse-charge inward document SHALL raise the blocking exception `reverse_charge_unsupported`.

6.4 The computation SHALL report per head: liability, credit used from each head, cash payable, and closing credit carried forward, all as exact decimal text. Cash payable SHALL never be negative, and credit used SHALL never exceed credit available.

6.5 Interest and late fee SHALL NOT be computed. WHEN the period's due date has passed THEN the read of the version SHALL report the read-time warning `due_date_passed` saying interest and late fee may apply and are entered at settlement; it SHALL NOT be stored in the version. (Owner decision 7.)

## 7. Recording a filing (a person records the filing; marking filed always needs a person)

7.1 The command `tax.return.mark_filed` SHALL record that a prepared version of a form was filed, with: the version id and the payload digest the person reviewed, the ARN, the filing date, at least one evidence object id (for example the acknowledgment PDF registered through `evidence.register`), and optional notes.

7.2 WHEN `tax.return.mark_filed` is requested THEN the system SHALL require a person's direct call (requirement 12.5) holding `entity:manage` with scope `tax:write`, and SHALL refuse any other caller. Its reach decision SHALL be `Floor` (`finance/copilot/reach/decision.rs:15`), and `act_gate::is_floor_operation` SHALL hold for its name, so no policy can let an AI-originated call execute it. (ADR-0011 item 4.)

7.3 WHEN the ARN is not 15 uppercase letters and digits, the filing date is before the period end or after today (Asia/Kolkata), an evidence object is missing, redacted or in another entity, or the digest differs from the stored version's digest THEN the command SHALL be refused with a named reason and nothing SHALL be stored. (Owner decision 12.)

7.3a WHEN the version is not the latest for its period, is `stale` (fingerprint recomputed under the entity lock), or has a blocking exception THEN `mark_filed` SHALL be refused with `version_stale` or `version_blocked` and the message SHALL tell the person to prepare again and compare with what was filed. (Owner decision 24.)

7.4 A (registration, form, tax period) SHALL have at most one filing record. A second `mark_filed` SHALL be refused with `already_filed`; a replay with the same idempotency key SHALL return the original receipt.

7.5 WHEN a GSTR-3B is marked filed and no GSTR-1 filing record exists for the same period THEN the command SHALL require the explicit flag `gstr1_filed_elsewhere: true` and SHALL store it. (Owner decision 11.)

7.6 A filed return's prepared versions, statement and review revisions SHALL stay readable unchanged. Later preparation for that period SHALL be refused with `period_filed`; corrections SHALL flow into later periods (requirements 2.3a and 2.4). A GSTR-2B statement MAY still be imported for a filed period: it changes nothing that was filed, and later returns read it (`several-gstins-and-late-credit.md` part B).

## 8. Settlement journal (C5: a settlement journal when tax is paid)

8.1 The command `tax.return.settle` SHALL record that tax for a filed GSTR-3B was paid: payment date, the cash account the money left from, challan identifiers, at least one evidence object, cash paid per head, optional interest and late fee per head with their expense accounts, and an optional reason when cash paid differs from the computed cash payable.

8.2 WHEN `tax.return.settle` executes THEN, in the same transaction, it SHALL post one balanced journal through the posting bridge (the `commit_journal` pattern of `finance/commercial/documents/posting.rs:298`): debit each output-tax account by the liability actually discharged for that head (credit set off into it plus cash paid for it, which equals the head's liability when cash paid equals the computed cash); credit each input-credit account by the credit used from it; credit the cash account by total cash paid plus interest and late fee; debit the interest and late-fee expense accounts by their amounts. The settlement row SHALL store the closing credit carried forward per head. Accounts SHALL resolve through the registration's `account_map`; the input-credit role SHALL fall back to the head's payable role when Phase 5c's input roles are not mapped, and the settlement SHALL say so. (Owner decision 8.)

8.3 The journal date SHALL be the payment date, which SHALL lie in an open fiscal period (`context::calendar::period_guard_for`, `calendar.rs:394`); a closed period SHALL refuse the command.

8.4 WHEN cash paid per head differs from the computed cash payable THEN the command SHALL be refused unless a reason is given, and the difference SHALL be recorded and shown.

8.5 A filed return SHALL have at most one live settlement. A settlement SHALL be corrected only by `tax.return.settlement.reverse`, which posts the exact mirror journal and records the reversal; a new settlement may then be recorded. No settlement or journal row SHALL be updated.

8.6 `tax.return.settle` and `tax.return.settlement.reverse` SHALL require a person's direct call (requirement 12.5) holding BOTH `entity:manage` and `journal:post`, with scope `tax:write`. Because authority rows grant on any one listed capability (`finance/commands/authority.rs:19-21`), the handler SHALL check both capabilities itself and refuse a caller holding only one with `FORBIDDEN`. Their reach decisions SHALL be `Exclude`.

8.2a WHEN the filed GSTR-3B version is `stale` or has a blocking exception at settlement time THEN `tax.return.settle` SHALL be refused with `version_stale` or `version_blocked`. (Owner decision 24.) Recording a payment made outside the app SHALL NOT release, prepare or schedule any payment. (Owner decisions 9 and 10.)

8.7 After a settlement the version SHALL report a credit tie-out: the closing credit carried forward per head against the ledger balance of the input-credit accounts; a difference SHALL be a warning on the next period's return.

## 9. The client-entry draft lane

9.1 `tax.gst.draft.save` and its revisions (`gst.rs:395-437`, `m20261029_000155_gst_drafts.sql`) SHALL stay readable, and SHALL stay writable until the owner confirms the cut-over for a registration. (Owner decision 18.)

9.2 WHEN the owner has confirmed the cut-over from a tax period THEN `tax.gst.draft.save` SHALL refuse that period and every later one with `books_return_active`, and stored draft revisions SHALL stay readable unchanged.

9.3 The GST tab SHALL open the books-derived returns. Draft working papers SHALL remain reachable from it as history.

## 10. AI tax operator (B9: a monthly agent run prepares the return, lists exceptions, and puts it in Needs you)

10.1 The AI tax operator SHALL be an `agent_automations` row with action kind `AGENT_RUN`, trigger `TAX_RETURN_PREP`, schedule `DAILY` (2c-3), registered and activated only by a `Principal::User` holding `policy:manage` and `entity:manage`. Its run-as person SHALL be the activator. It SHALL start in `NEEDS_REVIEW` (off). (Owner decision 16.)

10.2 WHEN the operator's daily pass runs THEN it SHALL first run a deterministic precheck (no model) under the run-as person's context narrowed to scopes `ledger:read` and `tax:read`, re-checking membership: compute the calendar; raise due reminders (section 11, system writes by the lane's worker context as in 2c-7); and select the (registration, form, period) triples whose period has ended, which are not filed, whose books fingerprint differs from their latest prepared version, and which have no operator preparation awaiting a person's approval.

10.3 For each selected triple the pass SHALL submit `tax.return.prepare` through `act_gate` exactly like any AI-originated write (ADR-0011 item 1): staged as a reach write under the server-derived binding of the declared profile `agent.tax_preparer` in Act mode, submitted through `command_gate::submit_reach` with origin `Trigger` under the run-as person's context narrowed to `ledger:read`, `tax:read` and `tax:write`, audited before forwarding, and judged by the workspace's active policy set. ALLOW SHALL execute under the policy's approval and record the preparer as `AUTOMATION` with the automation id; REQUIRE_APPROVAL SHALL hold the preparation for a person in the review queue; DENY SHALL record the refusing rule and prepare nothing. The narrowed context SHALL be sufficient for `tax.return.prepare` (`report:export` with `tax:write`) and insufficient for every other `tax.*` command, which need `entity:manage` and therefore scope `workspace:write` (`finance/authorization/roles.rs:146`). Automatic preparation SHALL be bounded to two submissions per (registration, form, period). GSTR-3B SHALL be submitted automatically only after a GSTR-2B statement for each month of the period exists or the statement's usual availability date has passed. (Owner decision 15.)

10.3a An automatic preparation executed under a policy ALLOW SHALL be visible as done for the person: the return page SHALL say "Prepared automatically under your policy" with the policy decision's set revision, and the recorded execution SHALL be the source Phase 3's "Done for you" lists (ADR-0011 item 6). Its correction is "Prepare again"; a prepared version changes no books, files nothing and is never used until a person exports or records a filing.

10.4 WHEN an automatic preparation executed (directly under ALLOW, or after a person approved it) THEN the operator SHALL start one trigger run (origin `trigger`, kind `TAX_RETURN_PREP`) whose model is offered only read-only tools, bounded to two model runs per (registration, form, period) and to the 2c trigger budgets. The run SHALL read the prepared version and its exceptions and write a briefing that orders the exceptions by impact, explains each in plain words, cites figures from tool results, and says what a person must do.

10.5 The trigger run's model SHALL be offered only read-only tools; it SHALL NOT be offered, and SHALL NOT be able to stage, `tax.return.prepare`, `tax.return.mark_filed`, `tax.return.settle`, `tax.return.settlement.reverse`, `tax.return.review`, `tax.filing.preferences.save`, or any payment or journal write. The operator's code SHALL dispatch no command other than the gated `tax.return.prepare` submission of requirement 10.3 and the system work items of section 11 and requirement 10.6.

10.6 WHEN a version is prepared by the operator (requirement 10.4) THEN the system SHALL create one work item in the `review` queue (item type `tax.return.ready`), deduplicated per version, with fixed content: form, period, due date, counts of blocking and warning exceptions, the version id and the conversation id. No model-written text SHALL enter a work item. It SHALL carry no GSTIN and no amount. (Owner decision 21.)

10.7 WHEN the run-as person loses membership or a required capability, or the row is suspended, cancelled or exhausted THEN the pass SHALL prepare nothing, start no run and raise no reminder, as the 2c lane rules require.

10.8 WHEN no model is configured THEN the gated preparation, reminders and work item SHALL still happen, and the run SHALL fail visibly with `MODEL_NOT_CONFIGURED` (2e-8).

## 11. Deadline reminders (5f: deadline reminders come from the calendar)

11.1 WHEN the operator's daily pass runs THEN, for each unfiled (registration, form, period), it SHALL create a work item `tax.return.due` at 7, 3 and 1 days before the due date, and `tax.return.overdue` on the first day after it (Asia/Kolkata dates), each at most once per stage, deduplicated by (registration, form, period, stage).

11.2 Reminders SHALL be deterministic and SHALL NOT start a model run.

11.3 A filed (registration, form, period) SHALL raise no further reminder; open reminder work items for it SHALL be resolved by the filing.

11.4 The calendar read (requirement 1.3) SHALL be available whether or not the operator is on, so Home's "Coming up" (Phase 3) can show deadlines.

## 12. Authorization, audit and isolation

12.1 Every new command SHALL go through `uow::execute`, require the caller-owned idempotency key, write its receipt and audit before any effect, and have one row in `finance/commands/authority.rs` (sorted; binary-searched at `authority.rs:1003-1006`) and exactly one reach decision in `finance/copilot/reach/decisions.rs`.

12.2 Every new read SHALL require scope `tax:read`, resolve the entity from the caller's binding, return money only as decimal text, and run read-only.

12.3 Every new table SHALL be append-only, enforced by a trigger that raises on UPDATE, DELETE and TRUNCATE, like `gst_draft_revisions` (`m20261029_000155_gst_drafts.sql:12-16`).

12.4 A return, statement, review, filing or settlement of one tenant or entity SHALL never be readable or writable from another.

12.5 A "person's direct call" SHALL mean a `Principal::User` (`finance/authorization/types.rs:49-52`) whose resolved context's channel is `REST` or `LOCAL` (`types.rs:14-20, 203`). The AI paths (chat approvals, `tools/invoke`, MCP and trigger runs) execute through `act_gate::resolve_lane`, which resolves the person's context on the `MCP` channel (`act_gate.rs:502`), and workers run on `WORKER`; each SHALL be refused by `tax.return.review`, `tax.gst.gstr2b.import`, `tax.return.mark_filed`, `tax.return.settle`, `tax.return.settlement.reverse` and `tax.filing.preferences.save` with `FORBIDDEN` reason `person_required`, whatever the principal. This check SHALL be in addition to their reach decisions, which already keep them off every model surface.

## 13. Web and mobile

13.1 The GST tab (`features/tax`, shown only for India by `taxTabs`, `tax-model.ts:222-233`) SHALL open a returns view: the filing calendar as a list (period, form, due date, status in words with an icon), and a return page per (form, period) with its summary by portal table, exceptions with a way to open the document or party that causes each, the GSTR-2B reconciliation, review decisions, export, recording the filing, and recording the settlement.

13.2 Every new screen SHALL follow the shared design specification (`/Users/jai/.agents/DESIGN.md`, applied through `/Users/jai/.agents/skills/frontend-design-spec/SKILL.md`): Tailwind token classes and `@finops/ui/primitives` (Radix dialog and select; no hand-rolled dialog, select, tabs, tooltip or popover), Lucide icons, one primary action per view, tabular numerals and right-aligned money, money shown exactly as the server's decimal text, status never by colour alone, an empty state of one sentence and one action, inline specific errors with a recovery action, and screenshots at 375px and 1280px in light and dark.

13.2a The return page SHALL show at most one primary action, chosen by the version's state in this order: no version or `stale` gives "Prepare again"; a version that is not `ready_to_export` because a review decision is missing gives "Review"; a version whose blocking exceptions all need a record fixed elsewhere gives no primary button, and each exception row offers a secondary "Open"; `ready_to_export` and not filed gives "Download portal file" (other formats in a secondary menu); a filed GSTR-3B without a live settlement gives "Record payment"; a filed GSTR-1 or a settled GSTR-3B gives none and the header states "Filed on {date}" or "Paid on {date}". "Record filing" SHALL be a secondary action. Each dialog has its own single primary.

13.3 Recording a filing SHALL be a dialog that shows the version, period and digest being confirmed, asks for the ARN, filing date and acknowledgment file, and states in words that the app does not file with the portal. Recording a settlement SHALL show the computed set-off and cash per head before confirm.

13.4 The Tasks page SHALL list `tax.return.ready`, `tax.return.due` and `tax.return.overdue` work items in words with a link to the return page.

13.5 The mobile app SHALL show the filing calendar and each return's status and exception count read-only.

## Non-goals (this phase)

- Filing through a GSP, the GSTN API or any partner; e-invoice IRN; e-way bills; live payment release; bank feeds.
- Amendments (GSTR-1A, B2BA, CDNRA and similar), annual returns (GSTR-9, 9C), composition returns (CMP-08, GSTR-4), the Invoice Furnishing Facility, monthly PMT-06 payments for quarterly filers, e-commerce operator tables, ISD, import of goods, Table 11 advances from the books, reverse-charge liability (Phase 5d), input-credit reversals in Table 4B other than the reversal for a bill voided after filing (requirement 2.3a), compensation cess (no pack component or account role), interest and late-fee computation, multiple GSTINs per tenant, a signed variant of `tax::service::tax_report`.
- Any AI write that marks a return filed, records a settlement, records a review decision or changes filing preferences.
