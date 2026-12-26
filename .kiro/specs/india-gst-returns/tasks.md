# India GST returns and the AI tax operator: tasks

Order: spec, then slices 1 to 12 from [design.md](design.md) section 11, each its own branch off `main` and its own pull request. Slices 1 to 9 deliver Phase 5e and do not depend on 2c. Slices 10 and 11 (Phase 5f) start only after 2c-2, 2c-3, 2c-4, 2c-7 and 2c-8 from `ai-operator/design-2cde.md` are on `main`. Slice 12 starts only after owner decision 18 is confirmed. Tick a box only with its proof (test name and result, screenshot paths); push only when told (CI quota), one push per slice.

Gate for every slice (AGENTS.md): from `apps/core`, `CARGO_INCREMENTAL=0 cargo test`; the counted container suite (`scripts/run-suite-counted.py`); both clippy invocations with `-D warnings`; golden parity and `schema_diff.rs`; `npx turbo run lint --filter=@finops/web` at zero warnings, typecheck and web tests; for UI, the token check `rg -n '#[0-9a-fA-F]{3,8}\b|-\[(#|\d)[^\]]*\]' src --glob '!*.css'` returns nothing, one primary action per view, and screenshots at 375px and 1280px in light and dark against the `/Users/jai/.agents/DESIGN.md` checklist. In the Claude sandbox, DB cases run from `apps/core/tests/india_gst_returns_db.rs` against a private Postgres (`LEDGERMIND_TEST_PG_HOST`); record when the container suite could not run.

Rules that span slices:

- Every slice that adds a table appends it to `tax::returns::APPEND_ONLY_TABLES` and to the `schema_diff.rs` extra-table list in the same pull request (Property 13 is one test over that list).
- Every slice that changes what preparation computes for the same inputs bumps `BUILDER_VERSION` in `fingerprint.rs` in the same pull request (slice 3 sets 1; slices 4, 5, 7, 8 bump to 2, 3, 4, 5).

- [ ] 0. Spec (requirements, design, tasks) reviewed by the owner, owner decisions 1 to 27 confirmed or changed.

## Slice 1: Filing calendar (requirements 1.1 to 1.7, 11.4, 12.5, 13.1, 13.2)

- [ ] 1.1 Capture the current GSTR-1 and GSTR-3B due-date rules, quarterly state groups and their sources; add `return_forms` and the `uqc-map` to `in-gst.json` as version `2026.2.0`.
- [ ] 1.2 `PackDescriptor.return_forms` (optional); `store::export`/`assemble` emit and read `RETURN_FORM` rows and the `RETURN_PREPARATION` capability; other packs unchanged.
- [ ] 1.3 Migration M1 `tax_filing_preferences` (new files, append-only trigger, schema_diff list); create `APPEND_ONLY_TABLES` with it.
- [ ] 1.4 `tax/returns/{mod,calendar,preferences}.rs`; the shared "person's direct call" check (`Principal::User` on `REST` or `LOCAL`); command `tax.filing.preferences.save` (authority row, `Exclude` decision, catalog line); read `tax/calendar`.
- [ ] 1.5 Tests: Property 10 (unit proptest); Property 13 (first table); DB: preferences revisions, quarterly start-month check, `person_required` on `MCP` and `WORKER` channels, pack round trip and seed upgrade idempotence.
- [ ] 1.6 Web: `ReturnsView` list, frequency select, all states; component tests; screenshots.

## Slice 2: Book records preview (requirements 2.1 to 2.3, 2.5 to 2.11)

- [ ] 2.1 Make `review::section`, `review::amounts` and `review::key` shared functions taking explicit facts, and widen `review::offline_export` to `pub(in crate::tax)` with its signature unchanged; draft-lane tests unchanged and green.
- [ ] 2.2 `tax/returns/books.rs` loader (basis-date assignment only) and builder: combined rate per line, one record per (document, combined rate), `tax_component_mismatch` and `tax_component_unknown` (cess included).
- [ ] 2.3 `classify.rs`: facts (stamped, else derived and frozen), supplier reference from the bound `ap_bills` row, sections with whole-document exceptions, HSN rows by combined rate, document summary.
- [ ] 2.4 Read `tax/return-preview` (no storage).
- [ ] 2.5 Tests: Properties 1, 2, 3; DB: documents issued through the real paths (intra-state and inter-state lines at 18% and 5% on one invoice, B2C large and small, export, a bill through `payables.bill.register` and `bill.post`, a bill issued directly, credit and debit notes, a void) previewed with exact values.

## Slice 3: Prepared versions, review decisions, signed tie-out (requirements 4.1 to 4.9, 12.1 to 12.5)

- [ ] 3.1 Migration M2 `tax_return_versions` (with `builder_version`), `tax_return_reviews` (append-only, schema_diff list, `APPEND_ONLY_TABLES`).
- [ ] 3.2 `fingerprint.rs` (`BUILDER_VERSION = 1`; inputs include the period's tax-bearing journal lines); `prepare.rs` (`tax.return.prepare`: authority `report:export`, handler scope `tax:write`, entity lock, expected version, no-op on equal fingerprint, size cap, nil rule); read-time conditions computed on read, never stored.
- [ ] 3.3 `review.rs` (`tax.return.review`, person's direct call).
- [ ] 3.4 `tieout.rs`: signed per-document check, period check by journal line date with named reconciling items, outside-document check.
- [ ] 3.5 Read `tax/return` with `stale`, `period_ended`, `due_date_passed`, `ready_to_export` and reasons.
- [ ] 3.6 Authority rows, reach decisions (`prepare` `Planned`, `review` `Exclude`), catalog lines; `api_v2_surface` and reach coverage green.
- [ ] 3.7 Tests: Properties 4 (including the `tax_report` agreement on a period without notes or voids), 14 (including a manual tax-bearing `journal.post` making the version stale), 15; Property 13 list gains the M2 tables; receipts and audit rows.
- [ ] 3.8 Web: `ReturnPage` (summary, tie-out panel, exceptions with secondary Open links, review dialog, primary-action rule of requirement 13.2a), route; component tests; screenshots.

## Slice 4: GSTR-2B import and reconciliation (requirements 3.1 to 3.6)

- [ ] 4.1 Capture the official GSTR-2B JSON specification; pin its field list (source, SHA-256) in pack data as `gstr2b.json_fields`; confirm the statement period convention for quarterly filers.
- [ ] 4.2 Migration M3 `gstr2b_statements` (append-only, schema_diff list, `APPEND_ONLY_TABLES`).
- [ ] 4.3 `gstr2b.rs` (quote-numbers scan, strict parse on pinned names only, `gstr2b_fields_unknown` on a missing money field, `cess_unsupported` rows, bounds); `statement.rs` command `tax.gst.gstr2b.import` from a media object.
- [ ] 4.4 `reconcile.rs`: supplier-reference keys through `review::key` on the raw `vendor_reference`, type pairing, review decisions `supplier_refs` and `note_links`, `supplier_reference_missing`, credit reductions and `credit_note_unlinked`; claimable set feeds GSTR-3B preparation; bump `BUILDER_VERSION` to 2; read `tax/gstr2b`.
- [ ] 4.5 Tests: Properties 5, 6, 7; Property 13 list gains `gstr2b_statements`; DB: refusal paths store nothing; replay; intake bill matches, direct bill does not.
- [ ] 4.6 Web: 2B upload, outcome counts and table, input-credit attestation dialog, supplier-reference and note-link entry; tests; screenshots.

## Slice 5: GSTR-3B and the liability computation (requirements 6.1 to 6.5)

- [ ] 5.1 `liability.rs` set-off algorithm over IGST, CGST and SGST; GSTR-3B sections; opening credit from a person's recorded balance or zero with `opening_credit_unknown`; reverse-charge blocking; `due_date_passed` as a read-time warning; bump `BUILDER_VERSION` to 3.
- [ ] 5.2 Read `tax/liability`.
- [ ] 5.3 Tests: Property 8 (with brute-force oracle); unit cases per statutory restriction; DB: recorded opening balance used.
- [ ] 5.4 Web: liability table; tests; screenshots.

## Slice 6: Export in portal format (requirements 5.1 to 5.7)

- [ ] 6.1 Capture and pin the GSTR-1 offline-upload JSON and GSTR-3B offline-utility JSON schema versions (URL, SHA-256) in pack data.
- [ ] 6.2 `export/json_writer.rs` (number tokens from `Decimal` text, float clippy lints denied) and `export/text.rs` (formula-prefix refusal on every text field).
- [ ] 6.3 `export/{gstr1_json,gstr3b_json,worksheet,rounding}.rs` (cess written as zero); offline CSV through an in-memory `SaveDraft` with rounded values; read `tax/return-export` refusing stale or not-ready versions; rounding acceptance in review decisions.
- [ ] 6.4 Tests: Property 11 (byte identity, re-parse of money tokens, source scan for `f64`/`f32`/`from_f64`/`as_f64`, formula-prefix refusal, stale refusal); golden export files from a synthetic version.
- [ ] 6.5 Web: export menu and rounding review; tests; screenshots.

## Slice 7: Recording the filing and forward corrections (requirements 2.3a, 2.4, 7.1 to 7.6, 11.3)

- [ ] 7.1 Migration M4 `tax_return_filings` (append-only, schema_diff list, `APPEND_ONLY_TABLES`).
- [ ] 7.2 `filing.rs` command `tax.return.mark_filed` (person's direct call, latest and not stale and not blocked, digest binding, ARN, date, evidence, GSTR-1 flag, `resolve_source_items`); preparation refuses filed periods.
- [ ] 7.3 Loader branches for late documents (`reported_late`) and voids after filing (`voided_after_filing`, blocking until the acknowledgment review decision); inward credit reversal in the next GSTR-3B; reconciling items for both in `tieout.rs`; `prior_filings` in the fingerprint; bump `BUILDER_VERSION` to 4.
- [ ] 7.4 Authority row; reach decision `Floor`; confirm `is_floor_operation` holds and `reach_coverage.rs` floor agreement passes.
- [ ] 7.5 Tests: Property 12 (including container cases through chat approval, `tools/invoke` and MCP under an allow-everything policy set, and direct calls on `MCP` and `WORKER` channels); Property 21; Property 13 list gains `tax_return_filings`.
- [ ] 7.6 Web: Record filing dialog with acknowledgment upload; void acknowledgment in the review dialog; tests; screenshots.

## Slice 8: Settlement journal and carried credit (requirements 6.1, 8.1 to 8.7)

- [ ] 8.1 Migration M5 `tax_return_settlements` (constant `form` column, composite foreign key to the filing; append-only, schema_diff list, `APPEND_ONLY_TABLES`).
- [ ] 8.2 `settle.rs` plan (output debit = set-off into the head plus cash paid; stored `closing_carry`) and commands `tax.return.settle`, `tax.return.settlement.reverse` (authority `journal:post`, handler also `entity:manage` and a person's direct call, refuses a stale or blocked filed version, open period, one live settlement, journal through the posting bridge, input-role fallback flag, `cess_unsupported`).
- [ ] 8.3 Carried opening balance: the next GSTR-3B reads the previous period's live settlement's `closing_carry`, smaller-of rule with `opening_credit_differs`; `prior_settlement` in the fingerprint; bump `BUILDER_VERSION` to 5.
- [ ] 8.4 Credit tie-out warning on the next period.
- [ ] 8.5 Tests: Property 9 (cash equal, below and above computed); Property 13 list gains `tax_return_settlements`; Property 19 one-of-two capability refusal; DB: closed period refused, reversal then re-settle, replay posts nothing new, carry-forward into the next period.
- [ ] 8.6 Web: Record payment dialog with `EntityPicker` cash account; tests; screenshots.

## Slice 9: Tasks surfacing and mobile status (requirements 10.6, 11.1, 13.4, 13.5)

- [ ] 9.1 Fixed-content builders for `tax.return.ready`, `tax.return.due`, `tax.return.overdue`.
- [ ] 9.2 Tasks source and mapping (`useDecisions.ts`, `decisions.ts`).
- [ ] 9.3 Mobile `GstReturnsScreen` read-only list.
- [ ] 9.4 Tests: Properties 17 and 20; Tasks and mobile component tests; screenshots.

## Slice 10 (5f-1): Operator rows, read-only precheck and gated preparation (requirements 10.1 to 10.3a, 10.5, 10.7, 11.1 to 11.3)

- [ ] 10.0 Confirm 2c-2, 2c-3, 2c-4, 2c-7 and 2c-8 are on `main`; re-read their final code and adjust names; confirm a run can park a proposal staged by code (not a model turn) and that a User run-as may bind a declared profile; record the result here. (Checked 25 December 2026: see "slices 9 to 11" in the log.)
- [ ] 10.1 Migration M6 (trigger-kind CHECK widened behind the name guard).
- [ ] 10.2 `TriggerKind::TaxReturnPrep`; `validate_action` vocabulary; activation gates (User, `policy:manage`, `entity:manage`).
- [ ] 10.3 Profile `agent.tax_preparer` and reach grant `tax_returns`; `tax/returns/reach.rs` reach tool (`Review::Policy`, no money, facts include the fingerprint); `tax.return.prepare` decision `Planned` to `Offer`; `validate_profiles` and reach coverage green.
- [ ] 10.4 `operator.rs`: read-only precheck under `[ledger:read, tax:read]`; reminders; candidate selection with the per-(registration, form, period) caps and the awaiting-approval rule; gated submission through `command_gate::submit_reach` with `Origin::Trigger` under `[ledger:read, tax:read, tax:write]`; ALLOW, held and DENY handling; provenance on executed versions.
- [ ] 10.5 Web: TriggersPanel row; held-preparation approval label in Tasks; "Prepared automatically under your policy" header line; tests; screenshots.
- [ ] 10.6 Tests: Properties 16 and 22; container: activation gates, AI activation refused before evaluation, suspended row, revoked run-as membership, a held preparation approved in Tasks creates the version, a stale held preparation fails `preview_stale`.

## Slice 11 (5f-2): The model briefing (requirements 10.4 to 10.6, 10.8)

- [ ] 11.1 Read tools in `tax/returns/copilot.rs`; capability group update.
- [ ] 11.2 Briefing step after an executed preparation; `tax.return.ready` work items; `trigger_tool_filter` strips reach specs for this kind; prompt line.
- [ ] 11.3 Tests: Property 18; `copilot_evals.rs` cases (briefing, refusal to offer filing or preparation to the model, injection in a party name stays data, no model configured).

## Slice 12 (gated on owner decision 18): Retire client-entry drafts for new periods (requirements 9.1 to 9.3)

- [ ] 12.1 Cut-over period per registration; `tax.gst.draft.save` refuses periods from it with `books_return_active`.
- [ ] 12.2 Draft history reachable from the GST tab; digests still verify.
- [ ] 12.3 Tests: refusal after cut-over; synthetic history readable (never owner data).

## Close-out

- [ ] 13. End-to-end in the browser against a local stack (roadmap Phase 5 scenario): issue intra-state and inter-state invoices, a credit note and a bill through the payables intake; import a synthetic GSTR-2B; prepare GSTR-1 and GSTR-3B; the signed tie-out holds and, for a period without notes or voids, equals the ledger tax report to the paisa; record the filing with an acknowledgment; record the payment; the settlement journal appears in the journal list and the next period opens with the carried credit; with the operator on under "Review everything", a new month's preparation appears in Tasks for approval, and after approval the version and briefing appear.
- [ ] 14. Update `docs/roadmap/2026-11-ai-run-suite.md` with a Phase 5e/5f progress section and `AGENTS.md` with the new commands, the `agent.tax_preparer` profile and env-free operator notes.

## Progress Log

Nothing below has been compiled or run by CI yet: Rust is only built there. A task is ticked when its checks have passed.

### 25 December 2026: slice 1, written, awaiting CI

- **1.1, 1.2** `in-gst 2026.4.0` with four due rules and three pinned file formats; `RETURN_FORM` rows and the `RETURN_PREPARATION` capability. The previous revision is kept as a fixture, and a test shows no code, role or rule changed.
- **1.3** `m20261225_000469_tax_filing_preferences`.
- **1.4** `tax.filing.preferences.save` and `GET reads/tax/calendar?from&to&registration_id`. A change to or from quarterly filing must start with a quarter.
- **1.5** Property 10 (unit), Property 13 (its list grows with each slice), preferences and the calendar per registration (DB).
- **1.6** Web: not done here.

### 25 December 2026: slice 2, written, awaiting CI

- **2.1** `review::section_of` takes explicit facts; the draft lane calls it through its old function, and its tests are unchanged. `key` and `offline_export` are widened in the slices that use them (4 and 6).
- **2.2, 2.3** `books.rs` (loader and records) and `classify.rs` (tables, HSN, document series). A document names its registration through its facts or its tax rows; one that names another India registration is not loaded.
- **2.4** `GET reads/tax/return-preview?registration_id&form&period_start&period_months&offset&limit`.
- **2.5** Properties 1, 2 and 3 (unit), and issued documents previewed with exact values (DB).
- The working-paper draft holds up to 10,000 rows of each kind instead of 100 (`tax::gst::MAX_ROWS`). A command still carries at most 64 KB, which is reached at roughly 130 full rows, so a client with more documents than that uses the returns prepared from the books.

### 25 December 2026: slice 3, written, awaiting CI

- **3.1** `m20261225_000470_tax_return_versions` (versions and reviews).
- **3.2** `tax.return.prepare`: `BUILDER_VERSION = 1`, everything the builder is given is hashed, an unchanged return adds nothing. Also refused: a disabled or composition registration, and a month of a quarterly filer.
- **3.3** `tax.return.review`: sends changes (`null` takes a decision back), stores the whole set.
- **3.4** `tieout.rs`. Output tax posted outside documents blocks; input tax posted outside documents is a warning and a named item, because it is never claimed (an expense claim with GST would otherwise stop every GSTR-3B).
- **3.5** `GET reads/tax/return` with `conditions`, `review`, `ready_to_export` and `not_ready`.
- **3.6** Authority rows, decisions (`prepare` `Planned`, `review` `Exclude`), catalog.
- **3.7** Property 14 and the tie-out over generated postings (unit); Properties 4 and 15 and the version life cycle (DB); Property 13 covers the new tables.
- **3.8** Web: not done here.

### 25 December 2026: slice 4, written, awaiting CI

- **4.1** The published GSTR-2B response schema v4.3 is pinned in the pack; the parser reads that version only and refuses when the pack pins another. A quarterly filer needs the statement of each month of the quarter (the portal keeps issuing them monthly).
- **4.2** `m20261225_000471_gstr2b_statements`.
- **4.3** `gstr2b.rs` and `tax.gst.gstr2b.import`. The file is an evidence object of type `GSTR2B_STATEMENT`, as a bank statement is, so the bytes never travel in a command. Documents the recipient rejected on the portal (`docRejdata`) give no credit and are not read.
- **4.4** `reconcile.rs`, `BUILDER_VERSION = 2`, `GET reads/tax/gstr2b?registration_id&period&version`. Totals are compared per document at two decimals and the smaller side is claimed. Blocked credit goes to 4(B)(1), unreviewed credit is not claimed, and credit on reverse charge waits for a person.
- **4.5** Properties 5, 6 and 7 (unit); import, refusals and matching (DB); Property 13 covers `gstr2b_statements`.
- **4.6** Web: not done here.

### 25 December 2026: slice 5, written, awaiting CI

- **5.1** `liability.rs`, `BUILDER_VERSION = 3`, tables 3.2 and 6 in the payload. Tax on reverse charge is computed and always cash. A credit-ledger balance is a review decision (`opening_credit`); without one the credit is zero with `opening_credit_unknown`. Credit taken back beyond what there is warns (`negative_credit`) and is not carried.
- **5.2** `GET reads/tax/liability?registration_id&period_start&period_months`.
- **5.3** Property 8 with the brute-force minimum (unit) and a recorded balance (DB). The algorithm was also checked outside Rust against 6,000 random cases on a 0 to 6 grid with a Python brute force.
- **5.4** Web: not done here.

### 25 December 2026: slice 6, written, awaiting CI

- **6.1** Both formats are pinned in the pack since slice 1. The exporters write GSTR-1 v4.1 and GSTR-3B v7.0, and refuse (`format_not_supported`) when the active pack pins another version. v5.0 (GSTR-1) and v7.1 (GSTR-3B) are listed by the portal but could not be opened.
- **6.2** The e-invoice work's `J` writer is reused; formula prefixes are refused in every text field.
- **6.3** `returns/export/{gstr1,gstr3b,offline}.rs`, `GET reads/tax/return-export?registration_id&form&period_start&period_months&version&format=json|csv|worksheet`. A refused file answers with every reason (`not_ready`, `exceptions`, `file_refusals`) and no content. Rounding is accepted by its digest (`rounding_accepted`).
- **6.4** Property 11 with the source scan, exact GSTR-3B text, the gate condition by condition (unit); acceptance and staleness on real documents (DB).
- **6.5** Web: not done here.

Written differently from the design, or left to the portal, for an accountant to look at:

- A GSTR-3B row whose credit notes exceed its sales is not written: the file is refused and the row is entered on the portal.
- 4(C) is the sum of the rounded rows above it, so the table adds up; a difference from the exact net is listed with the rounding.
- Services without a unit code are reported under `OTH` in the HSN summary. No official page was found that names another code for them.
- Table 5 of GSTR-3B (inward supplies without tax), interest and late fee are not in the file.
- Exports carry no shipping bill; the return warns about it.
- The offline tool's CSV files cover one month and only the tables the working papers' exporter supports.

### 25 December 2026: slice 7, written, awaiting CI

- **7.1** `m20261225_000472_tax_return_filings`. The row also keeps the ids of the documents the filed version reported and of the cancellations it accounted for (`document_ids`, `correction_ids`). What is late is decided by those lists and not by comparing times, so a document that issued while a return was being filed cannot fall between two returns.
- **7.2** `filing.rs`, `tax.return.mark_filed`. Preparing, reviewing and importing GSTR-2B are refused for a filed period (`period_filed`; the review and the statement by the GSTR-3B), and so is a filing frequency that would start inside or before one.
- **7.3** Late documents and cancellations go to the first period of the form that is not filed, and a cancellation not before the period its void journal is dated in ends. A filed version is held against the books by its figures and not by its fingerprint, because it cannot be prepared again: a later app or pack version, or a hand-posted journal that was taken back, does not put it out of date. `BUILDER_VERSION = 4`.
- **7.4** Authority row and decision `Floor`.
- **7.5** Property 12 (DB), with every principal and channel in `only_a_person_on_the_app_itself_acts_directly` (unit); Property 21 (DB); a cancelled bill's credit reversed in the next return (DB); Properties 13 and 15 cover filings. The refusals through chat approval, `tools/invoke` and MCP rest on the reach suites, which hold for every `Floor` operation; no case of its own was added there.
- **7.6** Web: not done here.

A bill in the books of one month and in GSTR-2B of a later one is covered by `several-gstins-and-late-credit.md` part B.

### 25 December 2026: slice 8, written, awaiting CI

- **8.1** `m20261225_000473_tax_return_settlements`. `cash_account_id` and `journal_id` may be empty: when credit covers all of the tax nothing is paid, and when there is no tax at all there is nothing to post, but the credit still has to be carried.
- **8.2** `settle.rs`, `tax.return.settle` and `tax.return.settlement.reverse`. Tax on reverse charge is debited to its own payable account, before the ordinary one. The bank account is an active asset account that is neither a tax account nor a sub-ledger's control account. A payment can be recorded in the caller's book only when that is the book the returns are compared with.
- **8.3** The next GSTR-3B opens with the live settlement's carry, or with the smaller per head when a person recorded another balance. A filed return keeps the opening credit it was filed with, so recording an earlier payment late does not put it out of date. `BUILDER_VERSION = 5`.
- **8.4** `credit_ledger_differs`, a warning on the next GSTR-3B. It is given only when the registration has its own input-credit accounts and is the only one that could use them.
- **8.5** Property 9 (unit); the refusals (either capability missing, an AI's channel, no open period, a second settlement, another amount without a reason), the replay, the carry and the mirror (DB); Properties 13 and 15 cover settlements.
- **8.6** Web: not done here.

The portal takes payment in whole rupees and the computation keeps four decimals, so the two usually differ and a reason is then needed (requirement 8.4 as written). A screen can fill it in.

### 25 December 2026: across slices 1 to 8

- Property 19 (`p19_every_return_command_is_covered_and_gated`, `api/v2/reach_coverage.rs`) for the seven new commands. The capabilities read says a settlement needs `entity:manage` as well as `journal:post`.
- Client: `packages/api-client/src/gst-returns.ts` with its tests; `tsc`, `vitest` and ESLint pass.
- No task is ticked: no Rust was compiled or run here. Web tasks (1.x, 3.8, 4.6, 5.4, 6.5, 7.6, 8.6) are open.

### 25 December 2026: several GSTINs and late credit, written, awaiting CI

The design, its decisions and its slices are in `several-gstins-and-late-credit.md`.

- **Several GSTINs.** `m20261225_000474`, `tax/several.rs`, `documents/tax_registration.rs`. Property 24 (unit) and `several_gstins_stay_apart` (DB). The tests no longer drop a constraint: a second GSTIN is enabled with the ordinary command.
- **Late credit.** `returns/late_credit.rs`. Property 23 (unit), `a_waiting_bill_follows_the_review_and_an_invoice_is_claimed_once` (unit) and `late_credit_is_claimed_once` (DB). `BUILDER_VERSION = 6`. No migration.
- Statements may be imported for a filed month, so 7.2 above no longer holds for them.
- No task is ticked: no Rust was compiled or run here.

### 25 December 2026: slices 9 to 11, server side, written, awaiting CI

**10.0, the prerequisites.** Read in the code of `feat/firms-stage-1`:

- 2c-2 (runs a trigger starts), 2c-3 (automation rows and their gates), 2c-4 (the worker lane) and 2c-7 (the daily sweep) are there: `copilot/conversations/{types,dispatch,lane,sweep,store,runner}.rs`, `finance/copilot/enterprise/{agent_triggers,schedules,profiles,service,types}.rs`, migrations `000162` to `000164`.
- 2c-8, server side, is there: a person's decision on a trigger's proposal runs through `resolve_proposal` and queues a continuation. Its screen was not looked at.
- **A run could not park a proposal staged by code.** Only the model loop did. `RunnerEngine::own_write` was added for it. A trigger run also always waited for a person, even under an ALLOW; `own_write` executes under one, as requirement 10.3 asks. The document trigger is unchanged.
- **A User run-as may bind a declared profile.** The binding of a run comes from the profile on its row (`ReachBinding::from_run`) and does not look at `principal_kinds`; the new profile declares `User` all the same.

**What was built.**

- **9.1** `reminder` and `ready` in `tax/returns/operator.rs`. The filing already resolved them (7.3).
- **10.1** `m20261225_000476_tax_return_trigger`. It stops if the check it replaces is not there.
- **10.2** `TAX_RETURN_PREP`, daily, `daily_cap` 1 to 10, `reminder_days` (at most four of 1 to 15; 7, 3 and 1 when left out). Turning it on needs a person with `policy:manage` and `entity:manage`.
- **10.3** Profile `agent.tax_preparer`, group `tax_returns`, tool `tax.prepare_return` (`finance/copilot/reach/tools/tax_return.rs`, beside the other reach tools and not in `tax/returns/`), decision `Offer`.
- **10.4** `operator.rs`. The daily job makes no run: it raises the reminders and queues one `agent.run` job per return. Each of those is an ordinary first job with its own run, lease and crash rules; the run makes its one gated write and then, if a version was made, the model explains it.
- **11.1** `get_tax_calendar`, `get_tax_return`, `get_gstr2b_reconciliation` (50 rows a read, 16 KB shown to the model).
- **11.2** The briefing, and `trigger_model_permits`, which gives the operator's model no reach tool.
- **Tests.** Properties 16 and 17 (`operator.rs`), 18 (`dispatch.rs`), 19 extended, 22 (its source half in `tax/returns/copilot.rs`; the rest is `p22_the_operator_prepares_under_the_policy`, DB: held and approved, allowed, refused, stale, rejected, no model, the cap, a filing, the daily job). Property 4.1a now covers the activation gate; the lane's own suites cover a suspended row and a person who left.

**Decisions where the spec was silent.**

- A submission counts for a return whatever automation made it, and the same books are never submitted twice: a refused or rejected preparation is not asked again until they change.
- A reminder is raised for the nearest named day that is not past, so a pass that did not run loses no reminder. The overdue notice may be raised up to 7 days after the due date. The operator looks 4 months back.
- A preparation that is refused, rejected, lapsed or out of date ends its run with one fixed sentence and no model.
- A chat may not name the profile `agent.tax_preparer` (`run_shape`). It has a reach grant, so without this a person's chat could have been offered the preparation and recorded it as the automation's.
- `policy` on a version (`GET reads/tax/return`) names the decision and the policy revision that allowed it, and is empty when a person approved it.

**Open.** 9.2, 9.3 and 10.5 (web and mobile). No task is ticked: no Rust was compiled or run here.

### 25 December 2026: 11.3 and expense claims, written, awaiting CI

- **11.3** `tax_operator_briefing_keeps_hidden_instructions_as_data` (`copilot_evals.rs`): an instruction in a supplier's name and one in an invoice number reach the model only as a tool's answer, one in a document's description does not reach it at all, and a model that obeys them writes nothing. That the model is offered reads alone and the missing model are in `p22_the_operator_prepares_under_the_policy`. The bank trigger's own case now hides one in a statement line (`a_model_that_asks_a_bank_run_to_write_cannot_stage_anything`); the document trigger already had one.
- **Expense claims** (`expense-credit` requirement 7). A purchase is compared per supplier invoice, of which a claim can hold several (`reconcile.rs`, `Invoice`). `BUILDER_VERSION = 7`. Property 25 (unit) and `a_claims_credit_is_claimed_like_a_bills` (DB).
- A held preparation, like any held tool call, now says `awaiting_approval` in `ai_tool_calls`.
