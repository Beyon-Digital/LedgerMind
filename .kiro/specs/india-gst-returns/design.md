# India GST returns and the AI tax operator: design

Requirements: [requirements.md](requirements.md). Paths are relative to the repository root. Every reference to existing code was read at `feat/ai-operator-remaining` (`f405fde`) on 19 November 2026; line numbers are from that tree.

## Review resolutions

Each objection from the adversarial review was checked against the code. All 24 hold in substance; two needed a different fix from the one suggested, as noted.

| # | Objection | Verified against | Resolution |
|---|---|---|---|
| 1 | 2B matching needs a supplier invoice number the books lack; debit-note semantics do not line up | Partly. `commercial_headers_v2` numbers only from the entity's series (`m20261002_000125…sql:318-322`), but the payables intake row `ap_bills` holds `vendor_reference` and a write-once `vendor_invoice_date` bound to the BILL header; the guard fixes `vendor_ref_norm`, which a CHECK ties to `upper(trim(vendor_reference))`, so the reference is fixed up to case and surrounding spaces (`m20261002_000128_create_finance_ap_lifecycle_v2.sql:14-25, 65`, guard `:264-283`; written by `payables::bills::register`, `finance/payables/bills.rs:161`). The reviewer's grep missed it. `DEBIT_NOTE` is the bill's correction kind (`types.rs:91-95`) | Supplier reference = `ap_bills` row, else a person's review decision, else `supplier_reference_missing` (no credit). Statement credit notes pair with book debit notes only through a person's link; unlinked ones each reduce credit (conservative). Requirements 3.4, 3.4a, 3.4b; section 7.6; owner decision 22 |
| 2 | Operator scopes cannot authorize `prepare` (needs `entity:manage`, which needs `workspace:write`) | Yes: `roles.rs:146`, `restrict_to_scopes` `types.rs:218-224`, `can_configure` `api/v2/tax.rs:39-41` | `tax.return.prepare` now needs `report:export` (effective on `ledger:read`, `roles.rs:147`) plus scope `tax:write`, checked in the handler. The narrowed context `[ledger:read, tax:read, tax:write]` can prepare and nothing else in the tax lane. Not fixed by granting `workspace:write`. Section 6; owner decision 9; Property 22 |
| 3 | Settlement authority row is OR semantics | Yes: `authority.rs:19-21` | Row lists `journal:post`; the handler also requires `entity:manage` and a person's direct call. Requirement 8.6; section 6; Property 19 asserts one-of-two is refused |
| 4 | Grouping by component rate splits intra-state lines at half rate | Yes: in-gst `GST18` = CGST 9 + SGST 9, `IGST18` = IGST 18 (`in-gst.json:38` onward); `commercial_line_taxes.rate` is per component (`…000125…sql:455-470`); `GstRecord.tax_rate` is single (`gst.rs:66`) | Group by the line's combined rate; one book record per (document, combined rate); mismatched CGST/SGST rates block. Glossary, requirements 2.5, 2.7; section 7.2; Property 3 |
| 5 | Late-document and void-after-filing logic scheduled before `tax_return_filings` exists | Yes | Moved to slice 7 with its own Property 21; slices 2-3 implement basis-date assignment only. Section 7.1, slice plan, tasks 7.x |
| 6 | Constant builder tag lets slices 4-8 return stale versions | Yes | `BUILDER_VERSION` constant in `fingerprint.rs`, bumped by every slice that changes the payload (4, 5, 7, 8); stored on the version; Property 14 covers a bump. Section 7.8 |
| 7 | Carry-forward from the previous settled period is never scheduled | Yes | Settlement stores closing carry per head (M5); slice 8 adds the carried opening balance and the smaller-of rule. Requirement 6.1; tasks 8.3 |
| 8 | Tie-out copies the unsigned `tax_report` read | Yes: `tax/service.rs:636-650, 660-666`; mirror keeps direction (`posting.rs:259-292`) | Signed tie-out (OUTPUT credit−debit, INPUT debit−credit) by journal line date, with named reconciling items. Requirement 4.4; section 7.4; Property 4; owner decision 25 |
| 9 | Wrong citation for the formula-prefix refusal; `offline_export` not reachable | Yes: `csv_cell` only quotes (`review.rs:907-913`); refusal is `review.rs:1006-1008` for the receiver name only; `offline_export` is `pub(super)` (`review.rs:1082`) | New `export::text_field` applies the 1006 check to every text field; task 2.1 also widens `offline_export` and builds an in-memory `SaveDraft` from rounded values. Requirement 5.6; section 7.9 |
| 10 | Client 2B field names misstated | Yes: `gst-import.ts:121-127` reads `txval`, `cgst`, `sgst`, `igst`, `cess`, `itcavl`, `rev` | Finding 2 and 7.5 corrected; the server reads only the field names pinned from the GSTN specification in slice 4 and refuses a missing money field. Requirement 3.2 |
| 11 | M5 foreign key has no `form` column | Yes | M5 written out with `form VARCHAR(6) NOT NULL DEFAULT 'GSTR3B' CHECK (form = 'GSTR3B')` and a composite FK. Section 4 |
| 12 | Cess treated as a head with no pack component or account role | Yes: roles only `CGST_PAYABLE`, `SGST_PAYABLE`, `IGST_PAYABLE` (`in-gst.json:9-13`) | Cess removed as a head this phase: a cess component blocks (`tax_component_unknown`), exports report zero, 2B cess makes a row non-matching. Deferred. Requirement 2.5a; owner decision 26 |
| 13, 14 | Operator writes outside `act_gate`; `Always` decision contradicts unattended execution; 2c-7 precheck widened to a write scope | Yes: ADR-0011:21; `Decision::Always` doc `reach/decision.rs:11-13` | The less safe default is reversed. Automatic preparation is now a gated reach write: decision `Offer`, `Review::Policy`, staged under a new declared profile `agent.tax_preparer` and submitted through `command_gate::submit_reach` (`copilot/command_gate.rs:285`) with `Origin::Trigger` (`act_gate.rs:69-83`). "Review everything" holds it for a person; ALLOW executions are the "Done for you" source. The precheck itself stays read-only (`[ledger:read, tax:read]`); `tax:write` is only on the gated submission. No ADR amendment is needed. Requirements 10.2-10.5; section 8; owner decision 15; Property 22 |
| 15 | Same as 2, plus Property 16 never checks a preparation succeeds | Yes | As 2; Property 22 asserts a preparation executes under the narrowed context and that the same context is refused for every other `tax.*` command |
| 16 | Portal JSON emission has no float-free design | Yes: `serde_json` without features (`apps/core/Cargo.toml:73`) | `export/json_writer.rs` writes number tokens from `Decimal` text; module denies float lints and a source scan forbids `f64`/`f32`/`from_f64`; Property 11 re-parses the output with the quote-numbers scan. Requirement 5.7; section 7.9 |
| 17 | Fingerprint omits journals and evaluation date | Yes | Fingerprint adds the period's tax-bearing journal lines, prior filings and settlements, and the builder version; date-dependent findings become read-time conditions never stored. Requirements 4.2, 4.6, 4.8, 6.5; section 7.8; Property 14 |
| 18 | `Principal::User` cannot tell AI calls from a person's | Yes: only `User` and `ServicePrincipal` exist (`types.rs:49-52`); the AI lane runs as the person | Handler rule is now "person's direct call": `Principal::User` and channel `REST` or `LOCAL`. The gate resolves AI calls on channel `MCP` (`act_gate.rs:502`), workers on `WORKER` (`types.rs:14-20`). Requirement 12.5; Property 12 restated over origins; Property 22 adds a source check of `operator.rs` |
| 19 | Property 9 contradicts the differing-cash case | Yes | Output debit is now "credit set off into the head plus cash paid for it", equal to liability only when cash paid equals computed cash. Requirement 8.2; section 7.11; Property 9 |
| 20 | A void after filing is not corrected forward and has no severity | Yes: `corrections.rs:78-103` posts the mirror at the void's date | `voided_after_filing` is blocking until acknowledged; outward tax stays as reported (overpaid, safe); inward credit is reversed in the next GSTR-3B; the ledger difference is a named reconciling item. Requirement 2.3a; owner decision 23; Property 21 |
| 21 | Property 13 split across slices and not covering every table | Yes | One test iterating a table list (`APPEND_ONLY_TABLES`); slices 1, 3, 4, 7 and 8 each append their tables. Section 10; tasks |
| 22 | Preparation cap per period, not per form | Yes: M2 PK includes `form` | Caps are per (registration, form, period). Requirement 10.3, 10.4; owner decision 16; Property 16 |
| 23 | Filing and settlement can bind a stale or blocked version | Yes | `mark_filed` and `settle` refuse a stale, non-latest or blocked version. Requirements 7.3a, 8.2a; owner decision 24 |
| 24 | Return page has no single primary action | Yes: `DESIGN.md:105, 209` | State-ordered rule for the one primary action. Requirement 13.2a; section 9 |

## Corrections of 25 December 2026

India tax depth (`.kiro/specs/india-tax-depth/`) merged after this design was written, and the official file formats were read. Where a later section disagrees with this one, this one holds.

| Section | What the design assumed | What is built |
|---|---|---|
| 1.3, 2.6, 7.2 | Issued documents do not stamp place of supply, GSTIN, HSN or units | `commercial_document_gst_facts` freezes them at issue, with the registration. The stamped facts are used; a document issued before them is derived and warned about |
| 1.5, 4.4, 7.4, owner decision 25 | `tax::service::tax_report` is unsigned and filters by posting time | It is signed and dated by accounting date now, and takes a registration. The tie-out keeps its own per-document read and must equal the report for every period, notes and voids included (Property 4) |
| 1.8, non-goal "multiple GSTINs" | One registration per workspace, so commands and reads name none | Every command and read here names its registration, and each document belongs to one. `tax.registration.enable` still allows one India registration per workspace, because `tax_codes.code` is unique; that is a separate change |
| 5 | A new pack version `2026.2.0` with a `uqc-map` | The version is `2026.4.0`. Units already map to GST codes (`units_of_measure.gst_uqc`), so there is no `uqc-map`. The data is `return_due_rules` and `return_files` |
| 2.6, 6.3, 7.7, 8.2 | Reverse charge blocks | It is recorded (`charge_basis`, `*_RCM_PAYABLE` roles). It is table 3.1(d), paid in cash, and debited to its own payable at settlement. Its credit is claimed only for documents a person lists in the review (`reverse_charge_credit`) |
| 3.5 | All tax on a matched bill is claimable | Each line's frozen `itc_eligibility` decides. A blocked credit is in 4(A)(5) and reversed in 4(B)(1), as CBIC Circular 170/02/2022-GST says; an unreviewed one is not claimed |
| 3.4, 7.6 | A match compares one record per rate with a statement row, exactly | GSTR-2B has one row per document with two decimals, so a match compares the document's totals per head, rounded half-up to two decimals. The smaller of the two is claimed |
| 4.2, 5.5, 7.8 | Accepting the rounding is a review revision, and the review revision is in the fingerprint | That would make every accepted version stale. The acceptance names the digest of the rounding schedule and is left out of the fingerprint |
| 4.5 | A review sends the whole decision set | A review sends the changes, merged into the last set, because a command carries at most 64 KB. Each stored revision is still the whole set |
| 7.2 | One record per (document, combined rate) | Zero-rate lines also split by nature (nil-rated, exempt, non-GST), which are different columns of table 8 |
| 7.8 | The fingerprint lists chosen row versions | It hashes everything the pure builder is given, so nothing it reads can be missed |
| 7.9 | A new `export/json_writer.rs` | `tax/export/json_writer.rs` from the e-invoice work is reused |
| 2.10 | Credit notes to unregistered customers are refused by the shared rules | The books know the original invoice, so such a note is 9B (CDNUR) when the original was B2C large, and nets table 7 otherwise. Without an original it blocks |
| 2.8 | A bill with no GST blocks | A purchase with no GST claims nothing, so it is a warning (`purchase_without_gst`). A sale with no GST code still blocks |
| 2.4, 7.1 | A document is late when it issued after the filing was recorded | It is late when no filed version lists it. A filing keeps the ids it reported, so nothing depends on two clocks |
| 2.3a, 7.1 | A cancellation goes to the period of its void journal | It goes to the first return still open that ends on or after that day, so one dated inside a filed period is not lost |
| 7.3a, 8.2a, 7.8 | A filed version is stale when its fingerprint differs | It is held against the books by its figures. It cannot be prepared again, so a new app or pack version would otherwise block its settlement for good. Its opening credit is the one it was filed with |
| 4.5, 3.1, 1.1 | Nothing said about changing the inputs of a filed period | The review of a period whose GSTR-3B is filed is closed (its statements stay open, see `several-gstins-and-late-credit.md` B.3), and a filing frequency cannot start in or before a filed period (`period_filed`) |
| 5.1, 7.9 | A negative row is exported | A GSTR-3B row that credit notes make negative refuses the file: the portal decides how the difference is carried |
| 4 (M5) | `cash_account_id` and `journal_id` are required | Both may be empty: credit can cover all of the tax, and a period without tax still carries its credit |
| 8.7 | The credit tie-out always runs | Only when the registration has input-credit accounts of its own and is the only India registration |

Official formats and figures, all read on 25 December 2026:

- Due days: GSTR-1 11th and 13th (`tutorial.gst.gov.in/userguide/returns/GSTR_1.htm`, FAQ 10); GSTR-3B 20th (`.../GSTR3B.htm`); quarterly GSTR-3B 22nd and 24th by state (`tutorial.gst.gov.in/offlineutilities/returns/QRMP_Advisory.pdf`, question 28). No day is stated for state codes 28, 97 and 99.
- GSTR-1 file: "GSTR1 - Save GSTR1 data" request schema v4.1 on `developer.gst.gov.in`. v5.0 is listed (23 February 2026) but the site answers 500 for its files.
- GSTR-3B file: "GSTR3B - Save GSTR3B data" request schema v7.0. v7.1 is listed (23 March 2026) and not served.
- GSTR-2B file: "GSTR2B - Get All Details" response schema v4.3. v4.4 and v4.5 are listed and not served.
- Table 13 numbers: Form GSTR-1 in the CGST Rules, Part B (`cbic-gst.gov.in/pdf/01062021-CGST-Rules-2017-Part-B-Forms.pdf`).
- Table 4 of GSTR-3B: Circular 170/02/2022-GST (`cbic-gst.gov.in/pdf/Circular-170-02-2022-GST.pdf`).

## 1. Findings that shaped the design

1. **The return lane today is a client-typed working paper.** `tax.gst.draft.save` (`apps/core/src/tax/gst.rs:395-437`) stores a whole `SaveDraft` JSON snapshot per (entity, month, version) in `gst_draft_revisions` (`m20261029_000155_gst_drafts.sql`). Records are typed or imported by the client (`GstRecord`, `gst.rs:35-80`), capped at 100 (`gst.rs:194-199`), and `summarize` always returns `ready_to_file: false` and `net_tax_payable: null` (`gst.rs:340`). This is gap C4. The section, credit and offline-export logic in `tax/gst/review.rs` is worth keeping: `section` (`review.rs:275-368`) classifies outward supplies, `prepare` (`review.rs:408`) matches GSTR-2B rows and builds schedules, `offline_export` (`review.rs:1082`) writes the official offline-tool CSVs with exact two-decimal checks (`two_places`, `review.rs:917`).
2. **The GSTR-2B parser lives only in the client.** `packages/api-client/src/gst-import.ts:10-45` (`exactJson`) quotes every JSON number token before `JSON.parse` so money never passes through a float, and `parseGstr2b` (`gst-import.ts:67-160`) reads the B2B invoice table (`docdata.b2b[].inv[]` with supplier `ctin`, and per invoice `inum`, `dt`, `txval`, `cgst`, `sgst`, `igst`, `cess`, `itcavl`, `rev`, `gst-import.ts:113-127`) and names every other non-empty table as unsupported. Its `amount()` helper is lenient about missing fields, and the client's names were never checked against the GSTN specification, so the server port does not copy them: it reads the names pinned from the official specification in slice 4 and refuses a row missing a pinned money field. The server cannot parse a 2B file, so neither a worker nor the AI can. `serde_json` is built without `arbitrary_precision` or `raw_value` (`apps/core/Cargo.toml:73`), so the server port uses the same quote-the-numbers scan rather than a crate feature that would change number handling crate-wide.
3. **Issued documents already hold everything a return needs, except some stamped facts.** `commercial_headers_v2` has kind, status, `party_id`, `document_number`, `series_id`, `issue_date`, `accounting_date`, `currency`, `snapshot_digest`, `void_command_id`, `journal_id` (`m20261002_000125_create_commercial_documents_v2.sql:309-379`); lines have `net_amount`, `tax_amount`, `tax_code`, `catalog_item_id`, `uom_code`, `quantity` (`:406-449`); `commercial_line_taxes` has one frozen row per component with `component_name`, `rate`, `tax_amount`, and nullable `jurisdiction VARCHAR(2)` and `registration_id` (`:455-470`). Kinds and sides: `INVOICE` and `CREDIT_NOTE` are receivable, `BILL` and `DEBIT_NOTE` payable; `DEBIT_NOTE` is the payable-side correction of a bill (`finance/commercial/documents/types.rs:37-105`). Issue posts `OUTPUT` tax meta for receivables and `INPUT` for payables (`posting.rs:154-157, 203-237`), but passes `None` for jurisdiction and registration (`posting.rs:229-231`). Place of supply and HSN are not stamped on issued documents yet: that is Phase 5c. The design therefore prefers stamped facts and otherwise derives them from the current party and item rows, freezing the derived value in the prepared version (requirement 2.6).
4. **The in-gst pack has no input-credit accounts.** Every in-gst code template posts each component to a `*_PAYABLE` role (`apps/core/src/tax/packs/in-gst.json`, roles `CGST_PAYABLE`, `SGST_PAYABLE`, `IGST_PAYABLE`), so input tax on bills debits the payable account (roadmap gap C3; Phase 5c corrects it). The settlement journal resolves input-credit roles when 5c has mapped them and otherwise falls back to the payable role; the journal stays balanced either way (owner decision 8).
5. **The ledger tax view exists but is unsigned.** `tax::service::tax_report` (`tax/service.rs:594-713`) reads `book_journal_lines.tax_snapshot` on an activated tenant (`:630-650`), takes `CASE WHEN debit_amount <> 0 THEN debit_amount ELSE credit_amount END` as the tax amount (`:642-643`), sums it per direction (`:660-666`) and filters by `posted_at` (`:602-613`). Issue posts credit-note output tax as a debit with direction `OUTPUT` (`posting.rs:223-251`), and a void mirrors the issue journal with debit and credit swapped but the same snapshot and direction (`posting.rs:257-292`, called from `corrections.rs:78-103` at the void's own accounting date). The report therefore adds credit notes and voids instead of subtracting them. The tie-out (requirement 4.4) reads the same projection with signs and by `book_journal_lines.accounting_date` (`m20261002_000117_create_posting_tables.sql:57-76`), so "export matches the ledger tax report to the paisa" (roadmap line 234) is executable against a signed view, and equals `tax_report` for periods with no note or void (owner decision 25).
6. **The filing floor is already in code.** `act_gate::is_floor_operation` (`finance/copilot/act_gate.rs:120-127`) matches `tax.return.*` names ending `.file`, `.filed`, `.mark_filed` or `.submit`, and `reach_coverage.rs:73-90` asserts that an operation is `Decision::Floor` exactly when the gate treats it as a floor. Naming the command `tax.return.mark_filed` makes the floor apply with no gate change; the coverage test then forces its decision row to be `Floor` (`reach/decision.rs:15`, precedent `payments.release` at `decisions.rs:213`). The settlement command must NOT match the floor pattern (it is `Exclude`, not `Floor`), so it is named `tax.return.settle`.
7. **Runtime packs already carry return-form slots.** Extension config rows include `RETURN_FORM` and `REPORTING_MAP` (`finance/extensions/types.rs:177-198`) and capability level `RETURN_PREPARATION` (`types.rs:66-77`). `tax/store.rs` exports only `TAX_RATE` rows and a `CALCULATION_SUPPORT` capability (`store.rs:290-330`), and the tax-runtime-packs design reserved `RETURN_PREPARATION` for 5e. Due-date rules therefore ship as pack data in a new in-gst pack version, installed by the existing seeding path (`store::ensure_bundled`, called from `api/v2/tax.rs:59-72`).
8. **Registrations are tenant-wide, one per pack and jurisdiction.** `tenant_tax_registrations` is UNIQUE `(pack_id, jurisdiction)` with `registration_number` (`m20260927_000108_tax_registrations.rs:28-42`), so a tenant has one GSTIN. Multiple GSTINs are deferred; every new table is still keyed by `registration_id` so the deferral needs no migration later.
9. **The 2c trigger lane is designed, not built.** At this commit there is no `agent.run` handler, `RunOrigin`, `TriggerKind` or `AGENT_RUN` action kind (a search of `apps/core/src` finds none); `agent_automations` allows only `ONCE|INTERVAL|NONE` schedules and `NONE|TOOL_READ|TOOL_PREVIEW` actions (`finance/copilot/enterprise/migrations/tenant.sql:43-49`). Phase 5f is designed as an extension of `design-2cde.md` 2c-2 (run origin, `create_trigger_run`, `dispatch::kind_*`, `trigger_tool_filter`), 2c-3 (AGENT_RUN rows, DAILY schedule, run-as owner, enqueue-time budgets), 2c-4 (the worker lane) and 2c-7 (deterministic precheck plus fixed-content work item). Slices 10 and 11 cannot start before those merge.
10. **"Needs you" is the workflow review queue.** `workflow::service::create_work_item` (`finance/workflow/service.rs:687`) creates deduplicated items, `list_work_items` (`service.rs:1363`) and `GET /api/v2/finance/reads/workflow/list_work_items` (`api/v2/domains/workflow.rs:742`) read them, and `workitem::resolve_source_items` (`finance/workflow/workitem.rs:609-632`) resolves open items for a source inside the resolving command's transaction. Phase 3's Home "Needs you" is not built; the Tasks page (`apps/web/src/features/tasks/useDecisions.ts`) is today's surface.
11. **Capabilities.** There is no tax-specific capability (`finance/authorization/roles.rs` defines none); tax writes use `entity:manage` plus scope `tax:write` (`api/v2/tax.rs:39-41`; `authority.rs:906-922`). `entity:manage` executes only with scope `workspace:write` (`roles.rs:146`), and `restrict_to_scopes` recomputes capabilities from the remaining scopes (`types.rs:218-224`), so any context narrowed below `workspace:write` loses it. `report:export` executes with `ledger:read` (`roles.rs:147`). Authority rows grant on any one listed capability (`authority.rs:19-21`). The design keeps `entity:manage` for configuration, review, filing and settlement, uses `report:export` plus `tax:write` for preparation, and checks settlement's second capability in the handler (owner decision 9).
12. **Telling a person from an AI path.** `Principal` has only `User` and `ServicePrincipal` (`types.rs:49-52`), and the AI paths execute as the person. The channel distinguishes them: `act_gate::resolve_lane` resolves the AI lane through `authorization::resolve_mcp` (`act_gate.rs:502`), giving channel `MCP`; the perimeter resolves `REST` (`authorization/adapters.rs:60`) and the local binary `LOCAL` (`adapters.rs:97`); workers run on `WORKER` (`types.rs:14-20`, accessor `:203`).
13. **The gate needs a declared profile for any reach write.** `reach::gate::check` (`reach/gate.rs:58-91`) requires a decision-table `Offer`, a declared agent profile (`enterprise/profiles.rs:85-114`, list at `:138`) with a reach grant (`reach/grants.rs:18-29`, today only `agent.ar_specialist` and `agent.ap_specialist`), Act mode and a capability ceiling covering the command's authority row. The only governed submission path is `command_gate::submit_reach` (`copilot/command_gate.rs:285`), which audits before forwarding to `act_gate::submit_command` (`act_gate.rs:874`); a held write is approved through the re-stage and `Origin::Human` submit path of `copilot/tools.rs:559-592`.

## 2. Dependencies and ordering

| Needs | For | State at this commit | If absent |
|---|---|---|---|
| Phase 5a/5b runtime packs | pack data, `ensure_bundled`, registrations | merged (`tax/store.rs`, `api/v2/tax.rs`) | n/a |
| Phase 4 party and item data | `parties.tax_treatment` (`m20261119_000159`), GSTIN validation and state (`master_data/validate.rs:143-153, 280`), `catalog_items.hsn_sac` (`m20261119_000161`) | merged | n/a |
| Phase 5c determination | stamped place of supply, registration, HSN and treatment on line taxes; input-credit roles | not built | derive from current records, warning `derived_not_stamped`; payable-role fallback in the settlement |
| Phase 5d India depth | reverse charge, HSN suggestion | not built | blocking `reverse_charge_unsupported`; `hsn_missing` stays a person's fix |
| Payables intake (`ap_bills`) | supplier reference for bills | merged (`m20261002_000128…sql:14-65`, `finance/payables/bills.rs:161, 799`) | n/a; directly issued bills get `supplier_reference_missing` |
| 2c-2, 2c-3, 2c-4, 2c-7, 2c-8 | run origin, AGENT_RUN rows, lane, precheck pattern, parked trigger proposals and their approval in Tasks | in progress on this branch | slices 10 and 11 wait; slices 1-9 do not depend on them |
| 2e-8 | `MODEL_NOT_CONFIGURED` for trigger runs | not built | run fails with the 2c-4 error; deterministic part still runs |

## 3. Module layout (backend)

A new module `apps/core/src/tax/returns/` beside `tax/gst/`, registered in `tax/mod.rs`:

| File | Purpose | Pure? |
|---|---|---|
| `mod.rs` | types (`ReturnForm`, `Frequency`, `TaxPeriod {start: YYYY-MM, months: 1\|3}`, `Head {Igst, Cgst, Sgst}` (no cess this phase, owner decision 26), `Exception`, `Severity`, `ReadTimeConditions`), operation constants, `APPEND_ONLY_TABLES` (the Property 13 list) | yes |
| `calendar.rs` | periods from preferences, due dates from `RETURN_FORM` rows, status, reminder stages, IST dates | yes, plus one tx reader |
| `books.rs` | load book documents for a period (one statement per table, keyset-bounded) and build `BookRecord`s | builder pure; loader tx |
| `classify.rs` | facts (stamped or derived), section via the existing `review::section` rules, HSN rows, document summary | yes |
| `gstr2b.rs` | quote-numbers scan, strict parse, statement validation | yes |
| `reconcile.rs` | one-to-one matching and outcomes; ITC claim set | yes |
| `liability.rs` | 3B tables, set-off, cash per head, carry-forward | yes |
| `fingerprint.rs` | `BUILDER_VERSION`, canonical input list and SHA-256 (the `hash` of `gst.rs:351-356`) | yes |
| `tieout.rs` | signed tie-out and reconciling items | builder pure; loader tx |
| `prepare.rs` | `tax.return.prepare` command; assembles version payload | tx |
| `reach.rs` | the `tax.return.prepare` reach tool (normalise, facts, `Review::Policy`, no money) used by the operator's gated submission | yes, plus facts reader |
| `review.rs` | `tax.return.review` command; decision schema | tx |
| `statement.rs` | `tax.gst.gstr2b.import` command | tx |
| `export/{json_writer,text,gstr1_json,gstr3b_json,worksheet,rounding}.rs` | float-free JSON writer; text-field formula refusal; portal-format files; rounding schedule | yes |
| `filing.rs` | `tax.return.mark_filed` | tx |
| `settle.rs` | `tax.return.settle`, `tax.return.settlement.reverse`; journal plan | plan pure; command tx |
| `preferences.rs` | `tax.filing.preferences.save` | tx |
| `copilot.rs` | read-only tool specs and handlers for the model | tx |
| `operator.rs` | 5f daily pass (read-only precheck, reminders, gated preparation submissions, run subject) | plan pure; executor tx |

To reuse the outward rules without the working-paper cap, `review::section`, `review::amounts` and the matching key `review::key` (`review.rs:178-189`) become `pub(in crate::tax)` functions that take the facts they need instead of a whole `SaveDraft` (`section` reads only the record, the business GSTIN and the period). `review::offline_export` (`review.rs:1082`, today `pub(super)`) also becomes `pub(in crate::tax)` with its signature unchanged, so the books lane can call it over an in-memory `SaveDraft` (section 7.9). The draft lane calls them exactly as before; its tests (`review.rs:663-855`, `gst.rs:452-563`) are the regression guard. No other behaviour of the draft lane changes until slice 12.

## 4. Data model (new tenant-template migrations only)

Numbers are taken at merge time as the next free after `main` (the latest today is `m20261119_000161_item_master_links`; 2c will take the next ones). Every table gets the append-only trigger pattern of `m20261029_000155_gst_drafts.sql:12-16` and is appended to the extra-table list in `tests-container/tests/schema_diff.rs` (the list holds `gst_draft_revisions` at `:278`). Each `down()` refuses, as `m20261119_000158_ai_run_profile.rs` does.

**M1 `tax_filing_preferences`** (slice 1)

```sql
CREATE TABLE IF NOT EXISTS tax_filing_preferences (
  entity_id UUID NOT NULL REFERENCES legal_entity_profile(entity_id),
  registration_id UUID NOT NULL REFERENCES tenant_tax_registrations(id),
  version INTEGER NOT NULL CHECK (version > 0),
  frequency VARCHAR(9) NOT NULL CHECK (frequency IN ('MONTHLY','QUARTERLY')),
  effective_from VARCHAR(7) NOT NULL CHECK (effective_from ~ '^[0-9]{4}-(0[1-9]|1[0-2])$'),
  created_by UUID NOT NULL,
  command_id UUID NOT NULL UNIQUE,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  PRIMARY KEY (entity_id, registration_id, version),
  CHECK (frequency = 'MONTHLY' OR substr(effective_from, 6, 2) IN ('01','04','07','10'))
);
```

**M2 `tax_return_versions`, `tax_return_reviews`** (slice 3)

```sql
CREATE TABLE IF NOT EXISTS tax_return_versions (
  entity_id UUID NOT NULL REFERENCES legal_entity_profile(entity_id),
  registration_id UUID NOT NULL REFERENCES tenant_tax_registrations(id),
  form VARCHAR(6) NOT NULL CHECK (form IN ('GSTR1','GSTR3B')),
  period_start VARCHAR(7) NOT NULL CHECK (period_start ~ '^[0-9]{4}-(0[1-9]|1[0-2])$'),
  period_months SMALLINT NOT NULL CHECK (period_months IN (1,3)),
  version INTEGER NOT NULL CHECK (version > 0),
  builder_version INTEGER NOT NULL CHECK (builder_version > 0),
  books_fingerprint VARCHAR(64) NOT NULL,
  payload JSONB NOT NULL CHECK (jsonb_typeof(payload) = 'object'),
  payload_digest VARCHAR(64) NOT NULL,
  pack_id VARCHAR(63) NOT NULL,
  pack_version VARCHAR(31) NOT NULL,
  preparer_kind VARCHAR(10) NOT NULL CHECK (preparer_kind IN ('PERSON','AUTOMATION')),
  automation_id UUID,
  created_by UUID NOT NULL,
  command_id UUID NOT NULL UNIQUE,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  PRIMARY KEY (entity_id, registration_id, form, period_start, period_months, version),
  CHECK ((preparer_kind = 'AUTOMATION') = (automation_id IS NOT NULL))
);
CREATE TABLE IF NOT EXISTS tax_return_reviews (
  entity_id UUID NOT NULL REFERENCES legal_entity_profile(entity_id),
  registration_id UUID NOT NULL REFERENCES tenant_tax_registrations(id),
  period_start VARCHAR(7) NOT NULL,
  period_months SMALLINT NOT NULL CHECK (period_months IN (1,3)),
  version INTEGER NOT NULL CHECK (version > 0),
  decisions JSONB NOT NULL CHECK (jsonb_typeof(decisions) = 'object'),
  decisions_digest VARCHAR(64) NOT NULL,
  reviewer UUID NOT NULL,
  command_id UUID NOT NULL UNIQUE,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  PRIMARY KEY (entity_id, registration_id, period_start, period_months, version)
);
```

Each review revision is the full decision set (the draft lane's whole-snapshot pattern), so the latest row is the current state and older rows are history. The payload never holds a read-time condition (period ended, `due_date_passed`, `stale`, `ready_to_export`); reads compute them (section 7.8). `preparer_kind = 'AUTOMATION'` rows also carry the policy decision id in the payload's `provenance` block, so the return page and Phase 3's "Done for you" can name the policy revision that allowed it.

**M3 `gstr2b_statements`** (slice 4): `(entity_id, registration_id, period VARCHAR(7) monthly, version, evidence_id UUID NOT NULL, raw_sha256 VARCHAR(64), parsed JSONB object, parsed_digest, complete BOOLEAN NOT NULL, unsupported_tables JSONB array, row_count INTEGER CHECK (row_count BETWEEN 0 AND 20000), created_by, command_id UNIQUE, created_at, PK (entity_id, registration_id, period, version))`.

**M4 `tax_return_filings`** (slice 7)

```sql
CREATE TABLE IF NOT EXISTS tax_return_filings (
  entity_id UUID NOT NULL,
  registration_id UUID NOT NULL,
  form VARCHAR(6) NOT NULL,
  period_start VARCHAR(7) NOT NULL,
  period_months SMALLINT NOT NULL,
  version INTEGER NOT NULL,
  payload_digest VARCHAR(64) NOT NULL,
  arn VARCHAR(15) NOT NULL CHECK (arn ~ '^[0-9A-Z]{15}$'),
  filed_on DATE NOT NULL,
  evidence_ids UUID[] NOT NULL CHECK (cardinality(evidence_ids) BETWEEN 1 AND 10),
  gstr1_filed_elsewhere BOOLEAN NOT NULL DEFAULT FALSE,
  notes VARCHAR(1000) NOT NULL DEFAULT '',
  filed_by UUID NOT NULL,
  command_id UUID NOT NULL UNIQUE,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  PRIMARY KEY (entity_id, registration_id, form, period_start, period_months),
  FOREIGN KEY (entity_id, registration_id, form, period_start, period_months, version)
    REFERENCES tax_return_versions (entity_id, registration_id, form, period_start, period_months, version)
);
```

The primary key is the "at most one filing" rule (requirement 7.4) in the schema, not only in code.

**M5 `tax_return_settlements`** (slice 8)

```sql
CREATE TABLE IF NOT EXISTS tax_return_settlements (
  settlement_id UUID PRIMARY KEY,
  entity_id UUID NOT NULL,
  registration_id UUID NOT NULL,
  form VARCHAR(6) NOT NULL DEFAULT 'GSTR3B' CHECK (form = 'GSTR3B'),
  period_start VARCHAR(7) NOT NULL,
  period_months SMALLINT NOT NULL CHECK (period_months IN (1,3)),
  kind VARCHAR(10) NOT NULL CHECK (kind IN ('SETTLEMENT','REVERSAL')),
  reverses_settlement_id UUID UNIQUE REFERENCES tax_return_settlements (settlement_id),
  payment_date DATE NOT NULL,
  cash_account_id UUID NOT NULL,
  challans JSONB NOT NULL CHECK (jsonb_typeof(challans) = 'array'),
  evidence_ids UUID[] NOT NULL CHECK (cardinality(evidence_ids) BETWEEN 1 AND 10),
  amounts JSONB NOT NULL CHECK (jsonb_typeof(amounts) = 'object'),
  difference_reason VARCHAR(500) NOT NULL DEFAULT '',
  input_role_fallback BOOLEAN NOT NULL,
  journal_id UUID NOT NULL,
  created_by UUID NOT NULL,
  command_id UUID NOT NULL UNIQUE,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  CHECK ((kind = 'REVERSAL') = (reverses_settlement_id IS NOT NULL)),
  FOREIGN KEY (entity_id, registration_id, form, period_start, period_months)
    REFERENCES tax_return_filings (entity_id, registration_id, form, period_start, period_months)
);
```

`challans` holds CPIN, CIN and bank reference, each bounded; `amounts` holds per head (IGST, CGST, SGST) `liability`, `credit_used_from` per head, `cash_computed`, `cash_paid`, `interest`, `late_fee` and `closing_carry`, all decimal text. The constant `form` column exists only so the composite foreign key can reference the filing's primary key. "One live settlement" is checked under the entity lock: settlements minus reversals for the period must be zero before a new settlement. The live settlement's `closing_carry` is the next GSTR-3B period's opening balance (requirement 6.1).

**M6 (slice 10) trigger kind**: drops and re-adds the 2c-2 run-origin CHECK on `ai_runs` with `TAX_RETURN_PREP` added to the `trigger_kind` list, behind the same DO-block guard 2c-3 uses so a wrongly guessed constraint name raises instead of silently passing (design-2cde.md:877). The AGENT_RUN trigger vocabulary itself is validated in code (`schedules.rs:197`, 2c-3), so `agent_automations` needs no change; the 2c-3 unique index on `(entity_id, action->>'trigger')` gives one operator row per entity.

No migration touches a posted table, and no existing column changes type.

## 5. Pack data (slice 1)

A new in-gst version (`2026.2.0`) of `apps/core/src/tax/packs/in-gst.json` adds a `return_forms` block. `PackDescriptor` gains an optional `return_forms` field (absent in the other five packs, so their manifests are unchanged), `store::export` emits one `RETURN_FORM` row per entry and a `RETURN_PREPARATION` capability `tax.return.in-gst.in`, and `store::assemble` reads them back. Rows:

- `gstr1.monthly`, `gstr1.quarterly`, `gstr3b.monthly`, `gstr3b.quarterly`: `{form, frequency, due: {month_offset: 1, day: N}}`; for `gstr3b.quarterly`, `due.by_state_group: {X: N1, Y: N2}` and `state_groups: {X: [state codes], Y: [state codes]}`; each with `source_ref` and `accessed_on`.
- `gstr1.portal_json` and `gstr3b.offline_json`: the pinned schema version, its official source URL and SHA-256 (the pattern of `official-offline-export.md:5-10`).
- `REPORTING_MAP` row `uqc-map`: unit-of-measure code to GST unit quantity code; unknown units map to `OTH` with a warning.

The day numbers, the state-group lists and the JSON schema files are captured from the current CBIC/GSTN sources when the slice starts and recorded with their provenance; the spec does not fix them, because a statutory value written into a spec goes stale. A change is a new pack version (requirement 1.4). The calendar reads the entity's ACTIVE pack version's `RETURN_FORM` rows, not the registration's pinned version, because due dates are not materialized into codes; a registration does not need `upgrade` to see a new calendar.

Per tax-runtime-packs requirement 1.6 the new version installs, activates and suspends `2026.1.0`; the code templates are identical, so `update_available` turns true but an upgrade changes no code.

## 6. Commands and reads

All commands go through `wire::command` (`api/v2/wire.rs:638`) and `uow::execute`; reads through `wire::read_tx` / `read_tx_prepared` (`wire.rs:819, 841`), the latter with the existing `seed` (`api/v2/tax.rs:59-72`). They are added to `api/v2/tax.rs` `OPS`/`READS` and `router()`.

| Operation | Authority row (any one) | Handler checks (all) | Caller | Reach decision | Effect |
|---|---|---|---|---|---|
| `tax.filing.preferences.save` | `entity:manage` | scope `tax:write` | person's direct call | `Exclude` (configuration) | `TAX_FILING_PREFERENCES` |
| `tax.return.prepare` | `report:export` | scope `tax:write` | person's direct call, or an AI path through `act_gate` | `Offer` from slice 10 (`Review::Policy`, no money; reach tool `tax/returns/reach.rs`, group `tax_returns`); `Planned` in slices 3 to 9 | `TAX_RETURN_VERSION` |
| `tax.return.review` | `entity:manage` | scope `tax:write` | person's direct call | `Exclude` (attestations are a person's) | `TAX_RETURN_REVIEW` |
| `tax.gst.gstr2b.import` | `entity:manage` | scope `tax:write`; reads the media object with `media:read` | person's direct call | `Always` | `GSTR2B_STATEMENT` |
| `tax.return.mark_filed` | `entity:manage` | scope `tax:write` | person's direct call | `Floor` | `TAX_RETURN_FILING`, `WORK_ITEM` |
| `tax.return.settle` | `journal:post` | `entity:manage` as well, scope `tax:write` | person's direct call | `Exclude` | `TAX_SETTLEMENT`, journal effects |
| `tax.return.settlement.reverse` | `journal:post` | same | person's direct call | `Exclude` | `TAX_SETTLEMENT`, journal effects |

Authority rows grant on any one listed capability (`authority.rs:19-21`), so a command that needs two capabilities lists one in its row and checks the other in the handler; settlement therefore lists `journal:post` and the handler refuses a caller without `entity:manage` (`FORBIDDEN`, reason `capability:entity:manage`). "Person's direct call" (requirement 12.5) is checked in the handler: `Principal::User` (`types.rs:49-52`) and `ctx.channel()` in `REST` or `LOCAL` (`types.rs:14-20, 203`), refused with `FORBIDDEN` reason `person_required`. Every AI path resolves on `MCP` through `act_gate::resolve_lane` (`act_gate.rs:502`) and workers on `WORKER`, so neither a service principal nor a person's identity used by an AI path can record a review, a filing, a settlement or preferences, whatever role or policy. The reach decisions keep the same commands off every model surface independently. `tax.return.prepare` accepts both kinds of caller because it is the one command the AI may reach, and only through the gate (section 8).

Preparation uses `report:export` rather than `entity:manage` because it changes no books, files nothing and attests nothing, and because `entity:manage` executes only with `workspace:write` (`roles.rs:146`): the operator's narrowed context must not hold workspace-admin scope. A side effect is that a finance manager (who holds `report:export` but not `entity:manage`, `roles.rs` `FINANCE_MANAGER_CAPABILITIES`) can prepare when granted `tax:write`; review, filing and settlement still need `entity:manage` (owner decision 9). `authority.rs` rows are inserted in sorted order (the registry is binary-searched, `authority.rs:1003-1006`; the sort test is `authority.rs:1139`).

| Read (`GET /api/v2/finance/reads/tax/...`) | Returns |
|---|---|
| `calendar?from&to` | per registration: preferences, periods, forms, due dates, status, latest version, filing, settlement |
| `return?form&period_start&period_months[&version]` | the version payload, read-time conditions (`stale`, `period_ended`, `due_date_passed`, `ready_to_export` with the failing reasons), filing and settlement |
| `return-export?form&period_start&period_months&version&format=portal_json\|offline_csv\|worksheet` | `{file_name, content_type, content, schema_version, rounding_schedule}` or `{blocked: [exceptions]}` |
| `gstr2b?period[&version]` | statement metadata and the reconciliation of the latest GSTR-3B version for that month |
| `liability?period_start&period_months` | the liability computation of the latest GSTR-3B version |

The export is a read because it writes nothing; whenever the version is exportable the bytes are deterministic from the stored version (requirement 5.4). The export read recomputes the read-time conditions first and refuses a stale or non-latest version (requirement 5.3).

## 7. Algorithms

### 7.1 Period assignment and the document set

**Basis-date assignment (slice 2).** For (registration, form, period) the loader selects the entity's headers with kind in the form's set (GSTR-1: `INVOICE`, `CREDIT_NOTE`; GSTR-3B: all four), status in (`ISSUED`, `VOID`), and basis date (`issue_date` for receivable kinds, `accounting_date` for payable kinds) inside the period. `VOID` headers whose `voided_at` precedes preparation are excluded from sections and counted in the document summary (2.3). For a `BILL` the loader also reads the bound `ap_bills` row (`UNIQUE (entity_id, header_id)`, `m20261002_000128…sql:53`) for the supplier reference; for any header it reads `original_header_id` (`…000125…sql:333`) so a debit note knows its bill.

**Forward corrections (slice 7, once `tax_return_filings` exists).** The loader adds:

- late documents: basis date in an earlier period that has a filing record and `issued_at` after that filing's `created_at`, not already carried by an earlier filed version (checked through the stored source lists of filed versions). They join the earliest open period's sections with the warning `reported_late` (requirement 2.4);
- voids after filing: headers whose period has a filing record, which were `ISSUED` in that filed version, and whose `void_journal_id` journal date lies in this period. Each raises `voided_after_filing`, blocking until the review decision acknowledging it exists, then a warning. After acknowledgment an inward document's claimed credit (from the filed version's claimable set) becomes a credit reversal in this GSTR-3B; an outward document's tax is not reduced (requirement 2.3a, owner decision 23).

Before slice 7 no filing can exist, so slices 2 to 6 need neither branch, and slice 7 bumps `BUILDER_VERSION` when it adds them.

### 7.2 Building a book record

Per document line: map each `commercial_line_taxes` row's `component_name` to a head (`IGST`, `CGST`, `SGST`/`UTGST`; anything else, cess included, is the blocking `tax_component_unknown`), parse each row's `rate` (`VARCHAR(31)`) as an exact `Decimal`, and compute the line's combined rate as their sum. In the in-gst pack an intra-state code splits its rate in half per component (`GST18` = CGST 9 + SGST 9, `GST5` = CGST 2.5 + SGST 2.5) while the inter-state code carries the whole rate on IGST (`IGST18` = IGST 18), so grouping by a component's own rate would put an intra-state 18% line at 9; the combined rate puts both at 18. A line with CGST and SGST rates that differ raises the blocking `tax_component_mismatch`. Per document: group lines by combined rate; each group is one book record whose taxable value is the sum of the group's `net_amount` and whose tax per head is the sum of its component rows; `tax_rate` is the combined rate. Invoice value is the header `gross_total` on every record of the document. Every number is the frozen column value; nothing is recomputed from a rate (requirement 2.5). Facts:

| Fact | Stamped source (5c) | Derived fallback |
|---|---|---|
| Counterparty GSTIN | line-tax / header detail stamp | `party_tax_identities` type `GSTIN`, validated with `tax::gst::valid_gstin` |
| Tax treatment | stamp | `parties.tax_treatment` |
| Place of supply | stamp | GSTIN state code; else shipping, billing, registered address region via `state_code_for_region`; overseas treatment gives `96` |
| Outward treatment | stamp or review decision | from treatment and components: `OVERSEAS` gives export with or without payment by IGST; `SEZ` likewise; zero-rate lines need the item tax category or a review decision |
| HSN/SAC, UQC | stamp | `catalog_items.hsn_sac`; `uom_code` through the `uqc-map` |
| Supplier reference (inward) | `ap_bills.vendor_reference`, `vendor_invoice_date` (fixed by the guard up to case and spaces, `m20261002_000128…sql:21-25, 65, 270-275`; its `row_version` is a fingerprint facts row) | the latest review decision `supplier_refs[header_id]`, only when no intake row exists; else none and the warning `supplier_reference_missing` |

The record carries `derived_facts: [names]`; any derived fact raises `derived_not_stamped` (warning).

### 7.3 Classification and sections

Each record is converted into the `GstRecord` shape and passed to the refactored `review::section`, so B2B, B2CL (with its period-dependent threshold, applied to the document's invoice value), B2CS, EXP, SEZ, nil/exempt/non-GST and CDNR follow exactly the rules the draft lane already proves. A document's records may land in different sections (for example its 18% lines in B2B and its 0% lines in the nil table), as the portal expects. An `Err(reason)` from `section` for any record of a document moves the whole document to the exceptions list as a blocking exception carrying that reason. The partition check (requirement 2.7, Property 3) runs on every preparation: every line is in exactly one record, every record of a non-excepted document is in exactly one section, and every excepted document contributes no record; a failure is an internal error, never a silent drop.

HSN rows group by (B2B or B2C, HSN/SAC, combined rate, UQC) summing quantity, taxable value and heads. The document summary groups `INVOICE` and `CREDIT_NOTE` headers by `series_id`: lowest and highest `sequence_number`/`document_number`, total, cancelled (status `VOID`), net issued.

### 7.4 Ledger tie-out

Source: `book_journal_lines` of the entity's canonical book with `tax_snapshot IS NOT NULL` (the projection `tax_report` uses, `tax/service.rs:636-650`; columns `accounting_date`, `tax_snapshot`, `posted_at` at `m20261002_000117_create_posting_tables.sql:66, 74, 76`). Signed amount per line: `OUTPUT` → `credit_amount − debit_amount`; `INPUT` → `debit_amount − credit_amount`. With signs, a credit note's output tax (posted as a debit, `posting.rs:223-251`) and a void mirror (debit and credit swapped, same direction, `posting.rs:257-292`) subtract. Component is the snapshot's component name, mapped to a head as in 7.2. One statement per check, keyed by the period's date range, bounded by the 10,000-document cap.

1. **Per-document check.** For each document in a section, the signed snapshot sum of its `journal_id` lines (plus its `void_journal_id` lines when it is voided) per (direction, head) equals the document's signed record values. A voided-before-preparation document is in no section, and its issue plus void lines net to zero.
2. **Period check.** `ledger(P)` = signed sum of every tax line whose `accounting_date` lies in period P, per (direction, head). `return(P)` = the version's per-head totals. Named reconciling items `R(P)`, each computed per document from the same lines: (a) late documents reported in P whose journal date is in an earlier period (subtract from `return`); (b) documents in P whose journal date is in another period, because a receivable document's `issue_date` and `accounting_date` differ (move by the journal's period); (c) void journals dated in P of documents reported in another period, including voids after filing (2.3a); (d) issue journals dated in P of documents voided before preparation of an earlier or later period. The check is `ledger(P) = return(P) + Σ R(P)` exactly at four decimals.
3. **Outside-document check.** Any tax line dated in P whose journal is neither a header's `journal_id` nor its `void_journal_id` is tax posted outside documents (for example a manual `journal.post` with tax metadata).

A failure of any check is the blocking `ledger_tieout` naming the difference and the lines. The version stores the three results and `R(P)` so the page can show them. The settlement journal carries no tax snapshot (7.11), so it never enters. `tax_report` is not changed: its unsigned `posted_at` view equals `ledger(P)` only for a period with no credit note, debit note or void, and the slice-3 DB test asserts exactly that on such a period, which is the roadmap acceptance check ("export matches the ledger tax report to the paisa") in executable form (owner decision 25).

### 7.5 GSTR-2B parsing

1. Bound the raw size (10 MiB) before reading it from the media backend.
2. `quote_numbers(text) -> String`: a single pass tracking string and escape state that replaces every number token outside strings with the same digits in quotes; a malformed token fails. This is a Rust port of `exactJson` (`gst-import.ts:10-45`).
3. `serde_json::from_str::<Value>` on the quoted text; every money field is now a JSON string and is checked with the draft lane's money rule (non-negative, at most 24 integer digits and 4 fractional digits, `gst.rs:129-142`).
4. Header: `gstin` must equal the registration's GSTIN; `rtnprd` (`MMYYYY`) must equal the requested month (requirement 3.3).
5. Tables: `docdata.b2b[]` (supplier `ctin`) with `inv[]` rows (invoice number, date `DD-MM-YYYY`, type, taxable value, IGST, CGST, SGST, cess, credit availability, reverse charge) and `docdata.cdnr[]` with `nt[]` rows (note number, date, note type credit or debit, same values). The exact JSON field names are NOT taken from this spec or from the client: they are captured from the official GSTN GSTR-2B JSON specification in slice 4 and pinned in the pack as `RETURN_FORM` data (`gstr2b.json_fields`, with source URL and SHA-256), like the export schemas. For reference only, the client parser reads `inum`, `dt`, `txval`, `cgst`, `sgst`, `igst`, `cess`, `itcavl`, `rev` (`gst-import.ts:113-127`) and was never checked against the specification. A row missing any pinned money field refuses the import with `gstr2b_fields_unknown`; nothing is read as zero by default. Every other non-empty `docdata` key is listed in `unsupported_tables`; `complete` is true only when that list is empty.
6. A row with non-zero cess is stored as read and marked `cess_unsupported`; it cannot match (books carry no cess, owner decision 26), so it claims nothing.
7. Bound: 20,000 rows.

### 7.6 Reconciliation and the claimable set

The books side of the key is never the book's own `document_number` (allocated from the entity's series, `issue.rs:330-331`), which a supplier's statement cannot contain. It is the supplier reference of 7.2:

| Book record | Key number and date | Pairs with statement row |
|---|---|---|
| `BILL` with an `ap_bills` row | `vendor_reference`, `vendor_invoice_date` | B2B invoice, or supplier debit note (cdnr type debit) |
| `BILL` without one, with review decision `supplier_refs[header_id]` | the recorded number and date | same |
| `BILL` with neither | none: outcome `IN_BOOKS_NOT_IN_2B`, warning `supplier_reference_missing`, no credit | none |
| `DEBIT_NOTE` (the buyer's correction of its `original_header_id` bill, `types.rs:91-95`) | the supplier credit note named in review decision `note_links[header_id] = {ctin, number, date}` | supplier credit note (cdnr type credit) |

The key is computed by the draft lane's `review::key` (`review.rs:178-189`: supplier GSTIN, `trim().to_ascii_uppercase()` of the number, date, kind) applied to the raw `vendor_reference`, not to Postgres's `vendor_ref_norm`, so both sides normalize the same way. A match also needs an equal reverse-charge flag and exact equality of every head; rows are consumed one-to-one (requirement 3.4). Ties (two book records with the same key) are both duplicate exceptions, never a guess. The claimable set is `MATCHED ∧ itc_available ∧ ¬reverse_charge ∧ attested ∧ ¬excluded`; nothing else enters 4A (requirement 3.5).

Credit reductions (requirement 3.4b), in this order: a linked pair (book debit note, statement credit note) reduces credit once, by the statement value when `MATCHED` and by the larger of the two per head when `AMOUNT_MISMATCH`; an unlinked book debit note reduces credit by its own tax; an unlinked statement credit note reduces credit by its tax. Each unlinked one raises `credit_note_unlinked`. Two unlinked records of the same correction over-reduce credit (more cash, never less); linking them removes the double count.

### 7.7 Liability and set-off

Inputs per head h in {I, C, S} (no cess this phase, owner decision 26): liability `L_h` (output tax net of credit notes, never below zero; a negative net raises `negative_liability` and is treated as zero), reverse-charge liability `R_h` (zero until 5d), credit available `A_h` = opening balance + claimable ITC − credit reductions (7.6) − credit reversals (2.3a), floored at zero with the warning `negative_credit` when the reductions exceed it. Opening balance (requirement 6.1): in slice 5, the person-recorded balance for the period or zero with `opening_credit_unknown`; from slice 8, the `closing_carry` of the live settlement of the immediately preceding GSTR-3B period when one exists, and when both exist and differ the smaller per head with `opening_credit_differs`. Algorithm (owner decision 6):

1. `u[I→I] = min(A_I, L_I)`; `r = A_I − u[I→I]`.
2. Needs after own credit: `n_C = max(0, L_C − A_C)`, `n_S = max(0, L_S − A_S)`. `u[I→C] = min(r, n_C)`, `r −= u[I→C]`; `u[I→S] = min(r, n_S)`, `r −= u[I→S]`.
3. Rule 88A (IGST credit fully used before CGST or SGST credit): `t = min(r, L_C − u[I→C])`, `u[I→C] += t`, `r −= t`; then the same for S.
4. `u[C→C] = min(A_C, L_C − u[I→C])`; `u[S→S] = min(A_S, L_S − u[I→S])`.
5. Remaining IGST liability `g = L_I − u[I→I]` (positive only when `r = 0`): `u[C→I] = min(A_C − u[C→C], g)`, `u[S→I] = min(A_S − u[S→S], g − u[C→I])`.
6. `cash_h = L_h − Σ_x u[x→h] + R_h`; `carry_h = A_h − Σ_y u[h→y]`.

Never C→S or S→C, never credit against `R`. Exact `Decimal` throughout. Property 8 checks the result against a brute-force minimum over every allocation satisfying the same constraints on small paise grids.

### 7.8 Fingerprint and versioning

```
fingerprint = sha256(canonical_json({
  builder: BUILDER_VERSION, form, period, registration_id, pack_version, preferences_version,
  documents:    [[header_id, row_version, status, snapshot_digest, void_command_id]...sorted],
  facts_rows:   [[table, id, row_version]...sorted],     // parties, identities, items, ap_bills
  tax_journals: [[journal_id, ordinal]...sorted],          // every tax line dated in the period (7.4)
  statement:    [[month, version]...],
  review_version,
  prior_filings:     [[form, period_start, months, version]...],   // from slice 7
  prior_settlement:  settlement_id | null                           // from slice 8
}))
```

`BUILDER_VERSION` is an integer constant in `fingerprint.rs`, stored on every version (`builder_version`, M2). Every slice that changes what preparation computes for the same inputs bumps it in the same pull request: slice 3 sets 1; slice 4 (claimable credit) 2; slice 5 (liability) 3; slice 7 (late documents, voids after filing) 4; slice 8 (carried opening balance) 5. A version prepared before a slice merges is therefore `stale` afterwards and is prepared again on demand or by the operator, instead of being returned unchanged under requirement 4.2. A test asserts that the payload's schema tag maps to the current `BUILDER_VERSION`, so a payload change without a bump fails CI.

Read-time conditions are not inputs and are not stored: `period_ended` and `due_date_passed` from `calendar::today_ist()`, `stale` from recomputing the fingerprint, `ready_to_export` from those plus the stored blocking list and review state. A read computes them each time; the stored exception list is a pure function of the fingerprint's inputs (requirement 4.8).

`prepare` takes `SELECT … FROM legal_entity_profile … FOR UPDATE` (as `gst.rs:427`), reads the latest version, returns it unchanged when the fingerprint is equal (requirement 4.2), else inserts `version + 1` after checking the caller's `expected_version`. Preparing a filed period is refused with `period_filed`. The tax-journal list is one indexed statement per period (`idx_book_journals_book_date`, `m20261002_000117…sql:46-47`), within the size cap.

### 7.9 Export and rounding

`export::gstr1_json(version) -> Bytes` and `export::gstr3b_json(version)` map the stored sections into the pinned schema (GSTR-1 tables `b2b`, `b2cl`, `b2cs`, `cdnr`, `exp`, `nil`, `hsn`, `doc_issue`; GSTR-3B `sup_details`, `inter_sup`, `itc_elg`, `intr_ltfee` per the pinned schema). Two-decimal fields go through `rounding::half_up_2(exact) -> (rounded, diff)`; every non-zero diff becomes a schedule row `{table, row_key, field, exact, rounded}`, and `Σ diff = exact_total − exported_total` is asserted (Property 11). Cess fields are written as `0` (owner decision 26).

**Float-free JSON emission.** `serde_json` is built without `arbitrary_precision` (`apps/core/Cargo.toml:73`), so a numeric `serde_json::Value` can only be built through `f64` or an integer. The exporters therefore never build a `Value` for money. `export::json_writer` is a small streaming writer: objects with keys in the pinned schema's order, strings escaped by `serde_json::to_string(&str)`, and money written as a raw number token from the rounded `Decimal`'s fixed two-place text (the `format!("{:.2}", n)` rendering `two_places` already uses, `review.rs:917-922`), after a check that the text matches `^-?[0-9]+\.[0-9]{2}$`. The module carries `#![deny(clippy::float_arithmetic, clippy::cast_precision_loss)]`, and a unit test scans the `export/` sources for `f64`, `f32`, `from_f64` and `as_f64` and fails on any. Property 11 re-parses every emitted file with the GSTR-2B `quote_numbers` scan (7.5) and compares every money token's text with the schedule's rounded text.

**Text fields.** `export::text::field(name, value) -> Result<&str, ExportBlock>` refuses a value starting with `=`, `+`, `-`, `@`, tab or carriage return. This is the check `offline_row` applies only to the receiver name today (`review.rs:1006-1008`); `review::csv_cell` (`review.rs:907-913`) only quotes and refuses nothing. The books exporters apply `text::field` to every text value (party names, document numbers, supplier references, notes).

**Worksheet and offline CSV.** The worksheet is a deterministic plain-text/CSV layout of GSTR-3B by portal table for manual entry. `offline_csv` builds an in-memory `SaveDraft` (never stored, never validated against the draft lane's 100-row cap, which lives in `validate`, `gst.rs:194-199`, not in `offline_export`) from the version's outward records, with money fields set to the rounding schedule's two-place values (so `two_places` accepts them), `reviewed: true` for records in a section, `sales_complete` and `registration_confirmed` from the version's review state, and calls `review::offline_export` (made `pub(in crate::tax)` in slice 2). When a record falls outside its supported set, `offline_export` already returns it as blocked, and the read reports that.

### 7.10 Filing

`mark_filed` checks a person's direct call (section 6), locks the entity anchor, loads the version by id, refuses it unless it is the latest version for the period, its recomputed fingerprint equals `books_fingerprint` (`version_stale`) and its stored blocking list is empty (`version_blocked`) (requirement 7.3a, owner decision 24), compares the supplied digest with `payload_digest`, validates ARN, date (period end ≤ date ≤ today in Asia/Kolkata) and evidence ids (`evidence_objects` in the entity, not redacted; `finance/evidence/migrations/tenant.sql:32`, `objects::fetch_in_scope` at `objects.rs:102`), checks `gstr1_filed_elsewhere` for GSTR-3B (requirement 7.5), inserts the filing row (the primary key refuses a second filing), and calls `workitem::resolve_source_items(tx, "tax_return", "<registration>:<form>:<period_start>:<months>", "filed", command_id)` so reminders resolve atomically (requirement 11.3).

### 7.11 Settlement journal

`settle::plan(liability, cash_paid, interest, late_fee, accounts) -> Vec<JournalLine>`:

Heads h in {I, C, S}. Let `set_h = Σ_x u[x→h]` (credit set off into h) and `paid_h` the cash paid for h.

- for each head h: DR `output_account(h)` by `set_h + paid_h`, the liability actually discharged. When `paid_h = cash_h` this equals `L_h + R_h`; an underpayment leaves the remainder as a credit balance on the payable account, an overpayment leaves a debit balance, so the ledger shows what really happened (a differing `paid_h` needs a stated reason, requirement 8.4);
- for each credit head y with use: CR `input_account(y)` by `Σ_h u[y→h]`, where `input_account(y)` is the 5c input role if mapped in the registration's `account_map` else `output_account(y)` (flag `input_role_fallback`);
- CR `cash_account` by `Σ paid_h + Σ interest_h + Σ late_fee_h`;
- DR interest and late-fee expense accounts by their amounts.

Balance: debits `Σ_h (set_h + paid_h) + Σ fees` = credits `Σ_y Σ_h u[y→h] + Σ paid_h + Σ fees`, since `Σ_h set_h = Σ_y Σ_h u[y→h]`. The row stores `closing_carry_h = carry_h` per head for the next period's opening balance (requirement 6.1). A non-zero cess amount in the request is refused with `cess_unsupported` (owner decision 26).

The command checks a person's direct call and both capabilities (section 6), validates the filing exists for the GSTR-3B, the filed version is not stale and has no blocking exception (requirement 8.2a), no live settlement exists, the cash account is a bank/cash chart account of the entity's book, and the payment date's period accepts posting (`period_guard_for`, `calendar.rs:394`), then posts through `commit_journal` (`posting.rs:298`) in the same transaction with `journal_key` `"tax-settlement"`, so replay names the same journal. Every line carries no tax snapshot (a settlement is not taxable activity), which keeps it out of the tie-out. `settlement.reverse` posts the mirror (the `load_journal_mirror` idea, `posting.rs:260`) and appends a `REVERSAL` row.

## 8. Phase 5f: the AI tax operator

Built on 2c, and every write the operator makes on the books lane goes through `act_gate` under the workspace policy (ADR-0011 item 1). The operator's only command is `tax.return.prepare`; reminders and `tax.return.ready` items are system work items written by the lane's worker context, the 2c-7 pattern (`design-2cde.md` section 7).

- **Trigger kind.** `TriggerKind::TaxReturnPrep` (2c-2 `types.rs`); `dispatch::kind_scopes` → `[ledger:read, tax:read]` for the model; `kind_mode` → Act only so the run row can carry the reach binding of the gated preparation; `kind_profile` → `agent.tax_preparer`; `trigger_tool_filter` for this kind removes every reach spec from what the model is offered, so the model sees only `ReadOnly` specs (Property 18). The binding is built by `ReachBinding::from_run` (`reach/gate.rs:25-32`) from the run row's server-set profile, never from the model or a client.
- **Profile and grant.** A new declared profile `agent.tax_preparer` in `enterprise/profiles.rs` (domain `tax`; tools: the three read tools below and the `tax.return.prepare` reach tool; modes analyze and act; capability ceiling `[report:export]`; effect ceiling `Preview`; `principal_kinds` including `User`, because the operator runs as the activating person, checked against the 2c-3 run-as binding rules in task 10.0) and a reach grant `{profile_id: "agent.tax_preparer", groups: ["tax_returns"], writes: true}` in `reach/grants.rs:18-29`. `validate_profiles()` and the reach coverage test cover both. No other profile gets the `tax_returns` group.
- **Reach tool** (`tax/returns/reach.rs`). `op` `tax.return.prepare`; decision `Offer`; `Review::Policy`; carries no money (the `ReachTool` money flag set false, `reach/tool.rs:123`); payload `{registration_id, form, period_start, period_months, expected_version}`; facts `{form, period_end, period_ended, books_fingerprint, latest_version, documents_in_scope, has_ledger_effect: false}`, so a stale preview fails `preview_stale:facts_changed` on approval. `required_scope` `tax:write`; `caps_all` `[report:export]`.
- **Automation row.** 2c-3 `validate_action` accepts `{trigger: "TAX_RETURN_PREP", daily_cap: 1..=10, reminder_days: subset of 1..=15 with at most 4 values}` with schedule `DAILY {hour_utc}`; default `hour_utc` 3 (08:30 in India), default `reminder_days [7, 3, 1]`, `max_runs` 400. Register and activate additionally need `entity:manage` and a `Principal::User` (the 2c-3 gate at `enterprise/service.rs:153` pattern); `run_as_user_id` is the activator. No AI path can create or activate it (`excluded_reason`, `act_gate.rs:109-110`).
- **Daily pass** (`tax/returns/operator.rs`, called from the 2c-4 lane on the first claim of a `DAILY` `TAX_RETURN_PREP` job, as 2c-7's precheck is):
  1. **Precheck (read-only).** Resolve the run-as context narrowed to `[ledger:read, tax:read]` and re-check membership (`act_gate::resolve_lane`, `act_gate.rs:463`); on failure stop with `TRIGGER_OWNER_UNAUTHORIZED`.
  2. `calendar::compute(today_ist)`; for each unfiled (registration, form, period) emit reminder work items for the stages due today (requirement 11.1) under the lane's worker context, dedupe `tax-due:{registration}:{form}:{period_start}:{months}:{stage}`, `source_kind "tax_return"`.
  3. Select candidates (registration, form, period): period ended; not filed; current fingerprint differs from the latest version's; no operator run for the same triple is `awaiting_approval`; gated submissions for the triple < 2 (counted from the operator's trigger runs for that triple, which records every submission whatever its verdict, so a held or denied one counts too); GSTR-3B only when a 2B statement exists for every month of the period or `today ≥` the usual availability date (the 14th of the next month, as `gstr2bExpectedDate` computes, `gst-import.ts:271-276`).
  4. **Gated submission**, per candidate, at most `daily_cap` per pass: `store::create_trigger_run` (2c-2) with subject `{registration_id, form, period_start, period_months, fingerprint}`, dedupe `agent.run:tax:{automation_id}:{registration}:{form}:{period}:{fingerprint}`, profile `agent.tax_preparer`. Under that run, resolve the context narrowed to `[ledger:read, tax:read, tax:write]` (this context holds `report:export` and `tax:write` and nothing that any other `tax.*` command needs, because `entity:manage` requires `workspace:write`, `roles.rs:146`), stage the reach tool with `reach::stage_in` (`reach/stage.rs:179`) and submit with `command_gate::submit_reach(…, Some(execution_id), Origin::Trigger)` (`command_gate.rs:285`), which audits `TOOL_INVOKED` before forwarding to `act_gate::submit_command` (`act_gate.rs:874`) where the policy decision is recorded:
     - ALLOW: `prepare` executes under the policy's approval with `preparer: Automation(automation_id)` and records the policy decision id in the version's `provenance`; the run continues to the model briefing.
     - REQUIRE_APPROVAL (the default under "Review everything"): the run parks `awaiting_approval` with the staged preparation as its pending proposal, the same parked-trigger-proposal path 2c uses (`design-2cde.md:820`), listed in Tasks as an approval (2c-8). A person's approval re-stages and submits it with `Origin::Human` (the path of `copilot/tools.rs:559-592`), then the run resumes into the briefing. A changed fingerprint fails it as `preview_stale:facts_changed` and the next pass may submit again within the cap.
     - DENY: the run completes with the refusing rule recorded; nothing is prepared.
  5. After an executed preparation: create one `tax.return.ready` work item per new version (requirement 10.6) with `safe_parameters {form, period_start, period_months, due_date, blocking, warnings, version, conversation_id}` and dedupe `tax-ready:{registration}:{form}:{period}:{version}`; the run's model briefing is the run's second step, bounded to two briefings per (registration, form, period).
  6. Nothing to do: complete the job with `{nothing_due: true}` as 2c-7 does.

  `operator.rs` dispatches no command by name other than through `submit_reach` with the `tax.return.prepare` tool; a unit test scans `operator.rs` and `tax/returns/copilot.rs` for the operation names `tax.return.review`, `tax.return.mark_filed`, `tax.return.settle`, `tax.return.settlement.reverse`, `tax.filing.preferences.save` and `tax.gst.gstr2b.import` and fails on any (Property 22).
- **Model run.** The briefing starts only after the preparation has executed (step 4); its initiating message is the fixed template "Started automatically: GST return prepared for {form} {period}. Read it with the tools and explain the exceptions." The run gets the 2c trigger budgets (8 steps, 6 tool calls, 60,000 tokens). Read tools (`tax/returns/copilot.rs`, registered in the `tax` capability group, `copilot/capabilities.rs:55-72`, contract version bumped, spec style of `tax/profile/copilot.rs:55`): `get_tax_calendar`, `get_tax_return` (summary, sections totals, first 50 exceptions with paging), `get_gstr2b_reconciliation` (paged, 50 rows). Outputs are bounded (16 KiB) and returned as data. The system prompt line for this kind says the model cannot file, settle or attest and must tell the person what to do.
- **Why the preparation goes through `act_gate`.** ADR-0011 item 1 puts "triggered or scheduled agent runs" on the same path as chat, REST and MCP (`docs/finance-os/adr/0011-policy-bounded-ai-autonomy.md:21`), and AGENTS.md says every AI write from a triggered run is judged by the active policy set. An unattended write by an `AGENT_RUN` automation is such a write even when its content is deterministic, so it is gated. The cost is that under "Review everything" each automatic preparation waits for a person's click; that is the safe default (owner decision 15), and a workspace that wants it unattended adds a policy rule allowing `tax.return.prepare` (no preset is changed by this phase, owner decision 27). Because the decision is `Offer` with `Review::Policy`, no ADR-0011 amendment is needed (an amendment is needed only for `Review::Always` tools, ADR-0011 "Amendment (19 November 2026)").
- **Visible and reversible (ADR-0011 item 6).** An ALLOW execution is recorded by the gate with its policy decision; the version's `provenance` names it, the return page header says "Prepared automatically under your policy" with the set revision, and Phase 3's "Done for you" reads the same execution rows. Its correction is "Prepare again": a version changes no books, files nothing and is never used until a person exports or records a filing.
- **Tasks.** `useDecisions.ts` gains a work-items source (`list_work_items` filtered to queue `review` and the three `tax.return.*` item types, tenant-scoped key); `decisions.ts` maps `tax.return.ready` to "GST return ready to review: {form} {period}, {n} need attention", `tax.return.due` to "{form} for {period} is due in {n} days", `tax.return.overdue` to "{form} for {period} is overdue", each linking to the return page. A held operator preparation is an ordinary approval row (2c-8 "Review what the AI drafted"), whose preview headline is the fixed text "Prepare GST return {form} for {period}".

## 9. Web and mobile

Per ADR-0012 the touched screens move to the shared specification (`/Users/jai/.agents/DESIGN.md`, through `/Users/jai/.agents/skills/frontend-design-spec/SKILL.md`): Tailwind token classes from `packages/ui/src/tailwind.css`, `@finops/ui/primitives` (`button`, `dialog`, `select`, `field`, `entity-picker`, `feedback`), Lucide icons with `stroke-icon`, no hex or arbitrary values (the `rg` token check), no Tailwind preflight. Legacy `tax.css` stays for the untouched draft-lane screens.

- **Returns view** (`apps/web/src/features/tax/returns/ReturnsView.tsx`), the first panel of the India "GST" tab (`tax-model.ts:222-233`; tab label becomes "GST returns"): a table (period, form, due date, status, exceptions) with 40px rows, numbers right-aligned in tabular numerals; status as text plus a Lucide icon (`CircleDashed` not due, `Clock` due soon, `AlertTriangle` overdue, `FileCheck` prepared, `CheckCircle2` filed, `Landmark` settled). One primary action: "Prepare" on the nearest due unprepared period. Empty state: "No GST registration is enabled." with "Set up GST". Loading: skeleton rows. A filing-frequency select above the list.
- **Return page** (`ReturnPage.tsx`, route `/app/tools/tax/returns/:form/:periodStart/:months` added beside `/app/tools/tax` in `app/routes.tsx:257`): header (form, period, due date, version, prepared by "you" or "automatically under your policy", `stale` banner "Your books changed after this was prepared"); sections as tables by portal table; tie-out panel (ledger, return, reconciling items, each as text with exact amounts); exceptions list grouped Blocking then Warnings, each row naming the document or party with a secondary "Open" to the existing record screens; GSTR-2B section with upload and outcome counts and a filterable table; Review dialog (completeness checkboxes, the eight-condition attestation with excluded documents, rounding acceptance, opening credit, supplier references, credit-note links, void acknowledgments). **One primary action** (DESIGN.md:105, checklist :209), chosen by state in this order (requirement 13.2a), every other action rendered secondary or ghost:

  | State | Primary |
  |---|---|
  | no version, or `stale` | "Prepare again" |
  | not ready because a review decision is missing (completeness, attestation, rounding acceptance, a void acknowledgment) | "Review" |
  | only blocking exceptions that need a record fixed elsewhere | none; each exception row has a secondary "Open" |
  | `ready_to_export`, not filed | "Download portal file" (offline CSV and worksheet in a secondary menu) |
  | GSTR-3B filed, no live settlement | "Record payment" |
  | GSTR-1 filed, or GSTR-3B settled | none; header text "Filed on {date}" or "Paid on {date}" |

  "Record filing" is always secondary (shown when ready and not filed), because a filing is recorded after the person acts on the portal.
- **Record filing dialog**: shows form, period, version and the first 12 characters of the digest; fields ARN, filing date, acknowledgment upload (media upload then `evidence.register`), notes; for GSTR-3B without a GSTR-1 filing a required checkbox "GSTR-1 was filed outside LedgerMind"; copy: "LedgerMind does not file with the GST portal. This records a filing you made." One primary "Record filing".
- **Record payment dialog**: per-head table (liability, credit used, cash computed, cash paid input prefilled with computed), interest and late-fee inputs, cash account through `EntityPicker`, challan fields, evidence upload, the reason field shown only when cash differs, a line when the input-role fallback applies; primary "Record payment".
- **AI operator setting**: the 2c-8 `TriggersPanel` (`features/automations/TriggersPanel.tsx`) gains a fourth row "Prepare GST returns and remind me of deadlines" with the same On/Paused/Not set up text states.
- Query keys extend `workspaceKeys.tax` (`apps/web/src/lib/query.ts:76-79`); typed client calls go into `packages/api-client/src/tax-v2.ts` (`taxV2Api`, `tax-v2.ts:198`), and the command count assertion in `packages/api-client/src/finance-v2.test.ts:76-77` is updated deliberately if the generated surface changes.
- **Mobile** (`apps/mobile/src/screens/tax/`): a read-only `GstReturnsScreen` list (period, form, due date, status text, exception count) reachable from `TaxScreen.tsx`; filing and settlement stay web-only this phase.

## 10. Correctness properties

Each property maps to one property-based test (deadline-free proptest, at least 256 cases unless stated) whose doc comment reads "Property N: … Validates: Requirements X.Y". DB properties run in `apps/core/tests/india_gst_returns_db.rs` (shared with the container suite as `tests-container/tests/india_gst_returns.rs`, the pattern of `party_item_data_db.rs`).

- **Property 1: Book records are a pure function of issued documents.** For generated document sets (kinds, statuses, dates, lines, components), building twice gives identical records; `DRAFT` and `QUOTE` never appear; a void before preparation contributes to no section; each record's values equal the frozen line and line-tax sums. Validates: Requirements 2.1, 2.3, 2.5.
- **Property 2: Basis-date period assignment.** With no filing records, a document lands in period P iff its basis date (issue date for receivable kinds, accounting date for payable kinds) lies in P. Validates: Requirement 2.2.
- **Property 3: No silent omission, grouped by combined rate.** For generated documents with intra- and inter-state lines at several rates, every line is in exactly one book record, records group by combined rate (an intra-state CGST 9 + SGST 9 line and an inter-state IGST 18 line both have rate 18), every record of a non-excepted document is in exactly one section, and an excepted document contributes no record. Validates: Requirements 2.5, 2.5a, 2.7, 2.8, 2.9, 2.10.
- **Property 4: Signed ledger tie-out is exact.** For generated sets of invoices, bills, credit notes, debit notes and voids posted through the real issue and void paths (DB), both tie-out checks hold at four decimals with signed amounts (a credit note and a void subtract); a manual tax-bearing journal in the period always raises `ledger_tieout`; and for a generated period with no note and no void, `ledger(P)` equals `tax::service::tax_report` over the same dates. Validates: Requirement 4.4.
- **Property 5: GSTR-2B parsing is exact and fail-closed.** For generated decimal lexemes (up to 24 integer and 4 fractional digits) rendered into a 2B document with the pinned field names, parsing returns the identical decimal text; no value passes through a float (a value that `f64` would round still round-trips); a fifth fractional digit, a negative, a missing pinned money field, a wrong recipient GSTIN or period, or an oversize file is refused; any other non-empty table sets `complete = false` and is named. Validates: Requirements 3.1, 3.2, 3.3.
- **Property 6: Reconciliation is one-to-one on supplier references.** Each statement row matches at most one book record and vice versa; a match holds iff supplier GSTIN, normalized supplier reference number and date, paired type, reverse-charge flag and every head are equal; a book's own `document_number` never takes part in a key; a bill without a supplier reference never matches. Validates: Requirements 3.4, 3.4a.
- **Property 7: Input credit is never over-claimed.** Claimed ITC equals the sum over `MATCHED ∧ available ∧ ¬RCM ∧ attested ∧ ¬excluded` documents minus credit reductions; adding an unmatched, unavailable, unattested or excluded document, or a bill without a supplier reference, never increases it; adding an unlinked debit note or statement credit note never increases it; with no statement it is zero. Validates: Requirements 3.4b, 3.5, 3.6.
- **Property 8: Lawful, minimal-cash set-off.** For generated liabilities and credits (exact paise, heads IGST, CGST, SGST), the allocation never uses CGST for SGST or the reverse, uses IGST against IGST first and exhausts it before any CGST or SGST credit is used while CGST or SGST liability remains, never sets credit against reverse-charge liability, never uses more credit than available, never yields negative cash, and its total cash equals the brute-force minimum over every allocation satisfying those constraints (brute force on grids up to 6 paise units per head, 256 cases). Validates: Requirements 6.2, 6.3, 6.4.
- **Property 9: Settlement journal balances and mirrors the computation.** For generated computations, cash paid per head (equal to, below or above the computed cash) and fees: debits equal credits; each output account's debit equals the credit set off into that head plus the cash paid for it, and equals the head's liability exactly when cash paid equals computed cash; each credit account's credit equals the credit used from it; the cash credit equals cash paid plus fees; the stored closing carry equals credit available minus credit used per head; the reversal is the exact mirror; a replay posts nothing new. Validates: Requirements 6.1, 8.2, 8.4, 8.5.
- **Property 10: Calendar determinism.** For every frequency, period and state code, the due date is a function of the pack rows only, lies after the period end, uses Asia/Kolkata dates, and a missing rule yields `due_rule_missing` rather than a date; reminder dedupe keys are unique per (registration, form, period, stage). Validates: Requirements 1.3, 1.4, 1.5, 1.6, 11.1.
- **Property 11: Export is pure, float-free and rounding is accounted for.** Exporting an exportable stored version twice is byte-identical; every exported two-decimal value equals the exact value rounded half-up; re-parsing each JSON export with the `quote_numbers` scan yields, for every money token, exactly the schedule's rounded decimal text (values chosen so that an `f64` round trip would change them); the rounding schedule lists every changed row and sums exactly to the total difference; a text field with a formula prefix blocks the export; a version with any blocking exception, or a stale one, exports nothing. Validates: Requirements 5.3, 5.4, 5.5, 5.6, 5.7.
- **Property 12: Filing is a person's direct act and binds what was reviewed.** Over generated principals (user, service principal), channels (REST, LOCAL, MCP, WORKER) and AI origins (chat approval, `tools/invoke`, MCP, trigger) under any policy set including allow-everything: every AI origin is refused before execution whatever the principal (no tool exists; `offered_reason` refuses a `Floor` op, `reach/gate.rs:38-53`), and a direct handler call on `MCP` or `WORKER` is refused with `person_required`; only a `User` on `REST` or `LOCAL` holding the capabilities records a filing; `is_floor_operation("tax.return.mark_filed")` holds and its decision is `Floor`; a digest other than the stored version's, a stale or non-latest version, or a version with a blocking exception is refused; a second filing is refused; a replay returns the original receipt. Validates: Requirements 7.1, 7.2, 7.3, 7.3a, 7.4, 12.5.
- **Property 13: History is append-only.** One test iterates `tax::returns::APPEND_ONLY_TABLES` and asserts that UPDATE, DELETE and TRUNCATE raise on each; the list must equal the set of tables created by this spec's migrations (checked against `schema_diff.rs`'s extra-table list), so a slice that adds a table without adding it here fails. Slices 1, 3, 4, 7 and 8 append `tax_filing_preferences`; `tax_return_versions`, `tax_return_reviews`; `gstr2b_statements`; `tax_return_filings`; `tax_return_settlements`. The same test asserts that preparing a filed period is refused and that settlements are corrected only by reversal rows and mirror journals once those tables exist. Validates: Requirements 7.6, 8.5, 12.3.
- **Property 14: Preparation is idempotent on its inputs.** Preparing twice with an unchanged fingerprint appends one version; changing any one fingerprint input (a document, a facts row, a tax-bearing journal in the period, the statement, the review, a prior filing or settlement, the pack or preferences version, or `BUILDER_VERSION`) appends exactly one more; changing only the evaluation date appends nothing and changes only read-time conditions; the stored exception list is identical for equal fingerprints. Validates: Requirements 4.1, 4.2, 4.3, 4.6, 4.8.
- **Property 15: Tenant and entity isolation.** Returns, statements, reviews, filings and settlements created in tenant A are invisible and unaddressable from tenant B and from another entity of A. Validates: Requirement 12.4.
- **Property 16: The operator is bounded.** Over generated day sequences, books changes, statement imports and policy verdicts: gated submissions per (registration, form, period) ≤ 2 whatever the verdicts, model briefings per (registration, form, period) ≤ 2, no new submission while one for the triple is awaiting approval, each reminder stage fires exactly once, a filed period gets nothing, and a suspended, cancelled or exhausted row or an unauthorized run-as person produces nothing. Validates: Requirements 10.2, 10.3, 10.4, 10.7, 11.1, 11.3.
- **Property 17: Work items carry fixed content only.** The `tax.return.*` work-item builders produce exactly the fixed key set, with no amount, no GSTIN and no model text, for any generated version and run output. Validates: Requirements 10.6, 11.2.
- **Property 18: The operator's model cannot write.** For generated owner capability sets (including `payment:release`, `journal:post`, `entity:manage`) and mixed tool lists, the set the model is offered and can stage for `TAX_RETURN_PREP` contains only `ReadOnly` specs and no reach operation (not even `tax.return.prepare`, which only the deterministic pass stages), and none of the operations named in requirement 10.5. Validates: Requirement 10.5.
- **Property 19: Every new command is covered and gated.** Each new command has exactly one authority row and one reach decision (`mark_filed` `Floor`; `settle`, `settlement.reverse`, `review`, `filing.preferences.save` `Exclude`; `prepare` `Offer` with a registered reach tool from slice 10, `Planned` before; `gstr2b.import` `Always`); each refuses a caller without `tax:write`; `settle` and `settlement.reverse` refuse a caller holding exactly one of `entity:manage` and `journal:post`. Validates: Requirements 7.2, 8.6, 12.1, 12.2.
- **Property 20: The UI never alters or colour-codes money and status.** For generated decimal strings and statuses, the returns list and return page render the server's money text verbatim with tabular numerals, and every status has visible text. (vitest with fast-check-style generated inputs; 100 cases.) For generated return states, the return page renders at most one primary button, and it is the one requirement 13.2a names. Validates: Requirements 13.1, 13.2, 13.2a.
- **Property 21: Corrections after filing flow forward and never touch the filed version.** Over generated sequences of issue, void and `mark_filed` across consecutive periods (DB): a document issued into a filed period after its filing appears once, in the earliest open period, with `reported_late`; a document voided after its period's filing raises `voided_after_filing` in the period containing the void's journal date, blocking until acknowledged; after acknowledgment an inward void reverses its claimed credit there and an outward void reduces nothing; each appears as a reconciling item and the tie-out holds; the filed version's bytes and digest never change. Validates: Requirements 2.3a, 2.4, 7.6.
- **Property 22: The operator's only write is a gated preparation.** Over generated policy sets (Review everything, an allow rule for `tax.return.prepare`, a deny rule) and run-as role and scope sets (DB): every automatic preparation reaches the books lane only through `command_gate::submit_reach` with `Origin::Trigger` and a recorded policy decision; under "Review everything" no version is created until a person approves; under ALLOW the version is created with `preparer_kind = 'AUTOMATION'` and its provenance names the decision; under DENY nothing is created; the narrowed context `[ledger:read, tax:read, tax:write]` succeeds for `tax.return.prepare` and is refused for every other `tax.*` command; and the source scan finds no other `tax.*` operation name in `operator.rs` or `tax/returns/copilot.rs`. Validates: Requirements 10.2, 10.3, 10.3a, 10.5.
- **Property 25: An expense claim is its suppliers' invoices.** Over generated purchases on different supplier invoices and statements: the comparison, the credit and the last day to claim are the same whether each purchase is a bill or all are lines of one claim; a line without the supplier's invoice is in no comparison; a claim and a bill on one invoice claim nothing for it; and after a return claimed some of a claim, exactly the rest still waits. Validates: Requirements 3.4, 3.5; `expense-credit` 7.2 to 7.5.

## 11. Slice plan

Each slice is one pull request off `main`, mergeable in order, with the AGENTS.md gate (`CARGO_INCREMENTAL=0` default suite, counted container suite, both clippy runs, web lint/typecheck/tests, golden parity, `schema_diff.rs`). In the Claude sandbox, DB properties run through `apps/core/tests/india_gst_returns_db.rs` against a private Postgres with `LEDGERMIND_TEST_PG_HOST` (the `usable_core_db.rs` pattern); the same cases are `#[path]`-included by `tests-container/tests/india_gst_returns.rs` for CI.

**Slice 1: Filing calendar.** Scope: pack `return_forms` data and `RETURN_PREPARATION` capability; `tax.filing.preferences.save`; `calendar.rs`; `GET reads/tax/calendar`. Files: `tax/packs/in-gst.json`, `tax/pack.rs`, `tax/store.rs`, `tax/returns/{mod,calendar,preferences}.rs`, `tax/mod.rs`, `api/v2/tax.rs`, `finance/commands/authority.rs`, `finance/copilot/reach/{decisions.rs,catalog.txt}`, `packages/api-client/src/tax-v2.ts`, `apps/web/src/features/tax/returns/ReturnsView.tsx` (+ test), `tax-model.ts`, `TaxPage.tsx`. Migration M1. Tests: Property 10 (unit); Property 13 created with `APPEND_ONLY_TABLES = [tax_filing_preferences]`; DB: preferences revision rules, `person_required` refusal on `MCP` and `WORKER` channels, pack round trip of `RETURN_FORM` rows (extends tax-runtime-packs P1/P2), seed upgrade to 2026.2.0 idempotent; web: list states (loading, empty, error, statuses as text). UI: returns list and frequency select; screenshots 375/1280, light/dark.

**Slice 2: Book records (read-only preview).** Scope: `books.rs` (basis-date assignment only; no filing exists yet), `classify.rs` (combined-rate grouping, facts including the `ap_bills` supplier reference), refactor of `review::section`/`amounts`/`key` to shared functions and widening of `review::offline_export` to `pub(in crate::tax)`; `GET reads/tax/return-preview` (computed on the fly, nothing stored) so the builder ships and is exercised before storage. Files: `tax/returns/{books,classify}.rs`, `tax/gst/review.rs` (visibility and signature only), `api/v2/tax.rs`. Migration: none. Tests: Properties 1, 2, 3; existing draft-lane tests unchanged and green; DB: issue real invoices, bills (through `payables.bill.register` and `bill.post`, and directly), credit and debit notes through the real issue path, including an invoice with an intra-state 18% line and a 5% line, and compare preview values. UI: none.

**Slice 3: Prepared versions, review decisions and tie-out.** Scope: `tax.return.prepare` (authority `report:export`, handler scope `tax:write`; decision `Planned` in this slice, becoming `Offer` with its reach tool in slice 10), `tax.return.review` (person's direct call), `fingerprint.rs` with `BUILDER_VERSION = 1` and the tax-journal input, `tieout.rs` (signed, with reconciling items), exceptions, read-time conditions, nil handling, size cap; `GET reads/tax/return`. Files: `tax/returns/{prepare,review,fingerprint,tieout}.rs`, `api/v2/tax.rs`, `authority.rs`, `decisions.rs`, `catalog.txt`, schema_diff list, web `ReturnPage.tsx` (summary, tie-out panel, exceptions, review dialog, primary-action rule), routes. Migration M2. Tests: Properties 4, 14, 15; Property 13 list gains the M2 tables; uow receipt and audit rows; stale detection after a manual tax-bearing `journal.post`; web component tests. UI: return page without 2B, export or filing.

**Slice 4: GSTR-2B import and reconciliation.** Scope: `gstr2b.rs`, `reconcile.rs` (supplier-reference keys, debit-note links, credit reductions), `tax.gst.gstr2b.import`, `GET reads/tax/gstr2b`; review decisions `supplier_refs` and `note_links`; claimable set into GSTR-3B preparation; the GSTR-2B JSON field list pinned in pack data; `BUILDER_VERSION` 2. Files: `tax/returns/{gstr2b,reconcile,statement,review}.rs`, `prepare.rs`, `fingerprint.rs`, `api/v2/tax.rs`, authority, decisions, catalog, schema_diff, web 2B section. Migration M3. Tests: Properties 5, 6, 7; Property 13 list gains `gstr2b_statements`; DB: import from a real media object, refusal paths store nothing, a bill posted through the payables intake matches by `vendor_reference`, a directly issued bill gets `supplier_reference_missing`; web: upload, outcomes table, attestation, supplier-reference and link entry. UI: 2B section and attestation dialog.

**Slice 5: GSTR-3B and the liability computation.** Scope: `liability.rs` (heads IGST, CGST, SGST), GSTR-3B sections (3.1, 3.2, 4A/4C/4D, 6.1 shape), opening credit from a person's recorded balance only (the carried balance arrives in slice 8), reverse-charge blocking, `due_date_passed` as a read-time warning, `BUILDER_VERSION` 3, `GET reads/tax/liability`. Files: `tax/returns/{liability,fingerprint}.rs`, `prepare.rs`, `api/v2/tax.rs`, web liability table. Migration: none. Tests: Property 8; unit tests for each statutory restriction; DB: a recorded opening balance is used, none gives `opening_credit_unknown`. UI: liability table on the GSTR-3B page.

**Slice 6: Export in portal format.** Scope: pin the GSTR-1 and GSTR-3B schema versions (source, SHA-256) in pack data; `export/json_writer.rs` (float-free), `export/text.rs` (formula refusal on every text field), `export/*`; rounding schedule and acceptance (a review decision; acceptance is an input through `review_version`, so no builder bump); offline CSV through the in-memory `SaveDraft`; `GET reads/tax/return-export` refusing stale versions. Files: `tax/returns/export/{json_writer,text,gstr1_json,gstr3b_json,worksheet,rounding}.rs`, `tax/packs/in-gst.json`, `api/v2/tax.rs`, web export menu. Migration: none. Tests: Property 11 (including the float source scan and the re-parse check); golden files generated from a fixed synthetic version and compared with the official sample structure captured in the slice (synthetic data only; owner evidence never becomes a fixture, per `gst-return-workspace/design.md`). UI: export menu, rounding review.

**Slice 7: Recording the filing and forward corrections.** Scope: `tax.return.mark_filed` (Floor; person's direct call; refuses stale, non-latest or blocked versions), reminder resolution, filed-period lock on preparation; the loader's late-document and void-after-filing branches (7.1), the `voided_after_filing` acknowledgment decision, the inward credit reversal and the reconciling items they create; `prior_filings` joins the fingerprint; `BUILDER_VERSION` 4. Files: `tax/returns/{filing,books,tieout,liability,review,fingerprint}.rs`, `api/v2/tax.rs`, `authority.rs`, `decisions.rs` (`Floor` row), `catalog.txt`, schema_diff, web dialog and acknowledgment entry. Migration M4. Tests: Property 12 including container cases through `tools/invoke`, MCP and a chat approval under an allow-everything policy set (`finance_copilot_act_gate.rs` pattern) showing none executes it; Property 21; Property 13 list gains `tax_return_filings`; `reach_coverage` floor agreement test stays green. UI: Record filing dialog; screenshots.

**Slice 8: Settlement journal and carried credit.** Scope: `tax.return.settle`, `tax.return.settlement.reverse` (authority `journal:post`, handler also `entity:manage` and a person's direct call; refuses a stale or blocked filed version), settlement plan of 7.11 with stored `closing_carry`, the carried opening balance into the next GSTR-3B (requirement 6.1, with the smaller-of rule), `prior_settlement` in the fingerprint, `BUILDER_VERSION` 5, credit tie-out warning. Files: `tax/returns/{settle,liability,fingerprint}.rs`, `prepare.rs`, `api/v2/tax.rs`, `authority.rs`, `decisions.rs`, `catalog.txt`, schema_diff, web dialog. Migration M5. Tests: Property 9; Property 13 list gains `tax_return_settlements`; Property 19 one-of-two capability case; DB: journal posted through the posting bridge, closed-period refusal, one live settlement, reversal then re-settle, replay, next period opens with the carried balance, a recorded balance that differs gives `opening_credit_differs` and the smaller value. UI: Record payment dialog.

**Slice 9: Tasks surfacing and mobile status.** Scope: the fixed-content work-item builders for `tax.return.ready`, `tax.return.due` and `tax.return.overdue` (pure functions used by slices 10 and 11; a person's own "Prepare" creates no work item), the Tasks mapping for the three item types, and the mobile read-only list. Files: `apps/web/src/features/tasks/{useDecisions.ts,decisions.ts,decisions.test.ts,TasksPage.test.tsx}`, `apps/mobile/src/screens/tax/GstReturnsScreen.tsx` (+ test), `TaxScreen.tsx`. Migration: none. Tests: Property 17 (builder), Property 20; mobile jest. UI: Tasks rows; mobile list.

**Slice 10 (5f-1, after 2c-2/3/4/7 merge): Operator rows, the read-only precheck and gated preparation.** Scope: `TriggerKind::TaxReturnPrep`, `validate_action` vocabulary, activation gates; the `agent.tax_preparer` profile and its `tax_returns` reach grant; the `tax.return.prepare` reach tool (`tax/returns/reach.rs`) and its decision moved from `Planned` to `Offer`; `operator.rs` precheck (reminders) and gated submissions (section 8, daily pass step 4) with the per-(registration, form, period) caps; the held-proposal path for an operator run; TriggersPanel row. Files: `copilot/conversations/{types,dispatch}.rs`, `finance/copilot/enterprise/{schedules,service,profiles}.rs`, `finance/copilot/reach/{grants.rs,decisions.rs,catalog.txt}`, the reach tool registry, the 2c lane file, `tax/returns/{operator,reach}.rs`, `apps/web/src/features/automations/TriggersPanel.tsx` (+ test). Migration M6. Tests: Properties 16 and 22 (unit plan plus DB day sequences under Review everything, an allow rule and a deny rule); container: activation needs a User with `policy:manage` and `entity:manage`, AI activation refused before evaluation, suspended row produces nothing, revoked run-as membership stops the pass, a held preparation approved in Tasks creates the version and resumes the run, a stale held preparation fails `preview_stale`. UI: operator row; the held-preparation approval row in Tasks.

**Slice 11 (5f-2): The model briefing.** Scope: read tools in `tax/returns/copilot.rs` and the capability group; the briefing step after an executed preparation and `tax.return.ready` work items; `trigger_tool_filter` removing reach specs from the model's list for this kind; prompt line; eval cases. Files: `tax/returns/{copilot,operator}.rs`, `copilot/capabilities.rs`, `copilot/conversations/dispatch.rs`, `tests-container/tests/copilot_evals.rs` (`cases()`), `tests-container/tests/finance_agent_triggers.rs`. Migration: none. Tests: Property 18; eval cases: the scripted model reads the return and writes a briefing; a model asking to file or to prepare again is not offered either tool; an injected instruction inside a party name stays data; no model configured gives `MODEL_NOT_CONFIGURED` while the version and work item still exist. UI: the conversation shows "Started automatically: GST return prepared" (2c-8 rendering).

**Slice 12 (gated on owner decision 18): Retire client-entry drafts for new periods.** Scope: a cut-over period per registration recorded by `tax.filing.preferences.save` (`books_from` field in the payload, no new table); `tax.gst.draft.save` refuses periods from it with `books_return_active`; draft history stays readable from the GST tab. Files: `tax/gst.rs`, `tax/returns/preferences.rs`, web. Migration: none (the preferences revision payload gains a nullable column only if needed: then a new migration adding `books_from VARCHAR(7)` to `tax_filing_preferences`). Tests: refusal after cut-over, history readable, the October owner draft's revisions still verify their digests (synthetic copy, never the owner's data).

## 12. Rejected alternatives

- **Generate books-derived records into `gst_draft_revisions` snapshots.** The 100-record cap, the client-typed schema and the whole-draft revision would carry over; a books-derived return would look editable by hand. Rejected: separate versions keyed to the books fingerprint.
- **Enable `serde_json` `arbitrary_precision`.** It changes every `Value` number crate-wide and risks the golden wire fixtures. Rejected for a local quote-the-numbers scan.
- **Compute the return from journals instead of documents.** Journals lack party, place of supply, document numbers and HSN. Documents are the source; journals are the tie-out.
- **A new `tax:file` capability.** Narrower, but changes the role matrix and role tests for one command; the person's-direct-call handler rule plus `Floor` gives the needed separation. Kept as an alternative in owner decision 9.
- **Granting the operator `workspace:write` so `entity:manage` takes effect.** It would give an unattended lane workspace-admin scope (organization, entity and policy management all hang on it, `roles.rs:146`). Rejected for `report:export` plus `tax:write` on preparation only.
- **Running the operator's preparation outside `act_gate`** (the first draft of this spec). It contradicted ADR-0011 item 1 and the `Always` decision it used. Rejected: the preparation is a gated reach write (section 8).
- **Matching 2B rows on the book's own document number.** The number comes from the entity's own series (`issue.rs:330-331`), so no supplier statement can contain it. Rejected for the supplier reference of 7.6.
- **Grouping records by a component's own rate.** Intra-state components carry half the rate (`in-gst.json` `GST18` = CGST 9 + SGST 9). Rejected for the combined rate.
- **Using `tax_report` as the tie-out oracle.** It is unsigned and filters by `posted_at` (`tax/service.rs:602-613, 642-643`). Rejected for a signed read by journal line date; `tax_report` is kept unchanged as a cross-check on periods without notes or voids.
- **A separate tax-calendar scheduler.** The 2c AGENT_RUN DAILY row already gives activation, budgets and a worker; a second scheduler would duplicate it (the same reasoning as design-2cde objection 5).
- **Letting the operator's model stage `tax.return.prepare`.** Nothing in preparation needs judgement, and a model choosing when to prepare adds risk without benefit. The deterministic pass stages it through the gate; the model only explains (Property 18).

## 13. Risks

- **Statutory data drift.** Due days, state groups and JSON schemas change by notification. They are pack data with provenance, re-captured at slice start and changed by pack versions; a missing rule shows `due_rule_missing` rather than a guess.
- **Quarterly filers and GSTR-2B periods.** How GSTN issues 2B for the months of a QRMP quarter must be confirmed in slice 4; the design reads every monthly statement whose month lies in the quarter and raises `gstr2b_missing` per missing month.
- **Derived facts before 5c.** Party data can change after issue; the prepared version freezes what it derived, and the warning says so. Returns prepared before 5c are reproducible but may differ from a later preparation.
- **Rounding.** Four-decimal books against two-decimal portal values produce small differences; the schedule makes each visible and needs a person's acceptance.
- **Volume.** 10,000 documents per side per period is a cap, not a design limit; larger periods need paging of the payload (deferred).
- **2c timing.** Slices 10 and 11 move with 2c; slices 1-9 deliver the 5e scope independently.
- **A deterministic proposal on the parked-trigger path.** 2c designs parking for model proposals (`design-2cde.md:820`); slice 10 parks a proposal staged by code. Task 10.0 confirms the 2c code accepts a run whose proposal was not produced by a model turn; if it does not, slice 10 adds that entry point in the 2c lane rather than a second approval path.
- **Approval load.** Under "Review everything" each automatic preparation is a click. The caps (two per form and period, none while one is waiting) bound it; a workspace can allow it by policy.
- **Bills outside the payables intake.** A directly issued bill has no supplier reference and claims no credit until a person records one; the warning names each such bill.

## 14. Owner decisions (defaults taken)

Each default is the safer choice: it claims less credit, files nothing, changes no posted history and keeps a person in the loop. Requirements cite these by number.

1. **Date basis.** Sales and credit notes by `issue_date`; bills and debit notes by `accounting_date` (the booking date that drives input credit). Alternative: document date for purchases.
2. **Late documents.** A document issued into an already-filed period is reported in the next open period with `reported_late`; amendments (GSTR-1A, B2BA and similar) are deferred. Alternative: block preparation until a person decides.
3. **Export rounding.** Books stay exact at four decimals; the export rounds each reported value half-up to two decimals, lists every change, and needs a person's acceptance when the list is non-empty. Alternative: refuse any value not exactly representable at two decimals (the draft lane's rule), which would block most real returns because the document calculator keeps four decimals (`calc.rs:33-37, 161-164`).
4. **Input credit.** Claimed only for documents matched one-to-one to GSTR-2B, available there, not reverse charge, and covered by a person's per-period attestation of the eight conditions (`ItcConditions`, `review.rs:40-49`), with per-document exclusions. Never automatic; never by the AI. Alternative: per-document attestation (heavier).
5. **Opening credit balance.** The previous GSTR-3B period's live settlement's closing carry when one exists (from slice 8); else a person's recorded balance; else zero with `opening_credit_unknown`. When a carried and a recorded balance differ, the smaller per head, with `opening_credit_differs`. Zero or the smaller value can only overstate cash, never claim unproven credit.
6. **Set-off allocation.** Statutory order (IGST first; IGST credit exhausted before CGST or SGST credit; no CGST↔SGST; reverse charge in cash), minimal total cash, ties broken by applying IGST credit to CGST before SGST. Alternative: proportional split of spare IGST credit.
7. **Interest and late fee.** Not computed; a person enters them at settlement; warning when the due date has passed.
8. **Settlement accounts.** One command records the challan payment and the set-off together; the input-credit role falls back to the payable role until Phase 5c maps input roles, and the settlement says so.
9. **Capabilities.** Preparation: `report:export` with scope `tax:write`, because it changes no books, files nothing and attests nothing, and because `entity:manage` would need `workspace:write` on the unattended lane; a side effect is that a finance manager with `tax:write` can prepare. Preferences, review, 2B import and filing: `entity:manage` with `tax:write`. Settlement: authority row `journal:post`, handler also requires `entity:manage`. Review, filing, settlement and preferences require a person's direct call (`Principal::User` on `REST` or `LOCAL`). Alternatives: a new `tax:prepare` and `tax:file` capability pair in `roles.rs`; or keep preparation on `entity:manage` and accept that the operator cannot prepare.
10. **Reach decisions.** `tax.return.mark_filed` `Floor`; `tax.return.settle`, `tax.return.settlement.reverse`, `tax.return.review`, `tax.filing.preferences.save` `Exclude`; `tax.gst.gstr2b.import` `Always`; `tax.return.prepare` `Planned` until slice 10, then `Offer` with `Review::Policy` under the `agent.tax_preparer` profile only. The operator's model is offered no write tool.
11. **GSTR-3B before GSTR-1 recorded.** Allowed only with the explicit flag "GSTR-1 was filed outside LedgerMind", stored on the filing. Alternative: block.
12. **ARN check.** Shape only: 15 uppercase letters and digits; at least one evidence object required. No claim that the ARN is genuine.
13. **Calendar source.** Statutory due dates as pack `RETURN_FORM` rows in Asia/Kolkata dates; a government extension is applied by a new pack version, with no per-workspace override this phase.
14. **Default frequency.** `MONTHLY` until a person chooses `QUARTERLY`.
15. **Automatic preparation is a gated AI write.** The operator's preparation is staged as a reach write and judged by the workspace policy with origin `Trigger`, like every AI write (ADR-0011 item 1). Under "Review everything" (every new workspace's default) each automatic preparation waits for a person's approval in Tasks; under an ALLOW it runs and is listed as done for the person. Alternative (rejected as less safe): run it outside the gate as deterministic code, which would need an ADR-0011 amendment.
16. **Operator defaults.** Off until a person activates it; daily at 03:00 UTC (08:30 IST); reminders 7, 3 and 1 days before and 1 day after; at most 2 gated preparation submissions and 2 model briefings per (registration, form, period), and no new submission while one is awaiting approval; `daily_cap` 1..=10; `max_runs` 400; the 2c per-run budgets (8 steps, 6 tool calls, 60,000 tokens).
17. **Size cap.** 10,000 outward and 10,000 inward documents per prepared version; GSTR-2B files up to 10 MiB and 20,000 rows.
18. **Client-entry drafts.** Stay readable and writable until the owner confirms a cut-over period per registration (slice 12); after that, new periods are refused and history stays readable. The owner's live October draft is untouched.
19. **Portal formats.** GSTR-1 as the GSTN offline-upload JSON; GSTR-3B as the offline-utility JSON plus a printable worksheet; both pinned to a schema version captured with URL and SHA-256 in slice 6. The existing offline-tool CSVs remain available.
20. **Foreign-currency documents.** Blocking exception `foreign_currency_valuation`; INR valuation from journal base amounts is deferred.
21. **Work-item content.** Counts, dates, form, period and ids only; no amounts, no GSTIN, no model text, because the review queue is visible to every member who can list work items.
22. **Supplier references and note links.** A bill's supplier reference is its payables intake row's write-once `vendor_reference` and `vendor_invoice_date`; for a bill without one a person may record it as a review decision; with neither, the bill claims no credit (`supplier_reference_missing`). A statement credit note pairs with a book debit note only through a person's link; unlinked ones each reduce credit, which can over-reduce credit (more cash) but never over-claim. Alternative: fuzzy matching on amount and date (rejected: a guess establishes credit).
23. **Voids after filing.** Blocking until a person acknowledges; then outward tax stays as reported (an overpayment until a credit note or amendment, both deferred) and inward claimed credit is reversed in the next GSTR-3B. Alternative: reduce outward liability in the next period (rejected: no portal table carries it without a note).
24. **Filing and settlement bind a current version.** `mark_filed` and `settle` refuse a stale, non-latest or blocked version; the person prepares again first. Alternative: allow with an acknowledgment of the difference (rejected: the settlement would post an unverified computation).
25. **Tie-out oracle.** A signed read of journal tax snapshots by journal line date, with named reconciling items; `tax::service::tax_report` is left unchanged and must agree on periods with no note or void. Alternative: change `tax_report` to signed amounts (deferred: it changes an existing read's output).
26. **Cess.** Not supported this phase: the in-gst pack has no cess component or account role, so a cess component blocks, exports write zero, 2B cess rows claim nothing, and a settlement with cess is refused. Alternative: add cess components and a `CESS_PAYABLE` role in a new pack version (deferred with its rate data).
27. **Policy presets.** This phase adds no rule to any preset; a workspace that wants unattended preparation adds a custom rule allowing `tax.return.prepare`. Alternative: add it to "Routine on its own" (a preset change the owner should make deliberately).

## 15. Deferred, and why

| Item | Why deferred |
|---|---|
| Reverse-charge liability and RCM credit | Needs Phase 5d's reverse-charge determination; until then RCM documents block |
| Stamped place of supply, HSN and treatment; input-credit accounts | Phase 5c; this phase derives and warns, and the settlement falls back to payable roles |
| Amendments (GSTR-1A, B2BA, CDNRA), Table 9 | Forward-only late reporting covers the common case; amendments need their own tables and rules |
| Table 11 advances from the books | Needs advance-receipt treatment in AR; the draft lane keeps its advance working papers; unapplied receipts can be flagged later |
| Input-credit reversals (4B) other than a bill voided after filing, ineligible credit journals | Needs rule data and a reversal journal design; the credit tie-out warning shows the gap |
| Compensation cess | The in-gst pack has no cess component or account role (`in-gst.json:9-13`); needs a pack version with rates and a `CESS_PAYABLE` role; cess blocks meanwhile (owner decision 26) |
| A signed `tax::service::tax_report` | Changes an existing read's output; the tie-out uses its own signed read (owner decision 25) |
| Reducing outward liability for a void after filing | Needs a credit note against a voided document or an amendment table (owner decision 23) |
| Fuzzy 2B matching for bills without a supplier reference | A guessed match would establish credit; a person records the reference instead (owner decision 22) |
| Interest and late-fee computation | Rule data and day-count rules; person-entered meanwhile |
| IFF, PMT-06 monthly payments for quarterly filers | Separate forms and payment flow; quarterly filers get the quarterly returns only |
| GSTR-9/9C, CMP-08/GSTR-4, e-commerce operator tables, ISD, import of goods | Outside the roadmap's 5e statement |
| Multiple GSTINs per tenant | `tenant_tax_registrations` is UNIQUE `(pack_id, jurisdiction)`; keys already carry `registration_id` |
| Foreign-currency valuation in exports | Needs a decision on journal base amounts versus a declared rate |
| Portal or GSP submission, e-invoice IRN, e-way bill | Out of the roadmap ("prepare and export") |
| Email or push reminders | Phase 7 outbound email; reminders are in-app work items |
| Mobile filing and settlement | Phase 3 native migration; mobile is read-only here |
| Per-workspace due-date overrides | A pack version covers statutory extensions; local overrides add an unaudited source of truth |
| Paging large prepared versions | The 10,000-document cap covers the launch segment |
