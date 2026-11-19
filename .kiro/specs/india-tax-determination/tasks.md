# Automatic tax determination on documents: tasks

Order: spec, then twelve slices (1, 2, 3, 4a, 4b, 5 to 11), each its own pull request off `main`, merged in order. Until slice 9 no bundled pack is determining, so production tenants behave as today (Property 20); slices 4a to 8 test against the fixture pack `apps/core/tests/fixtures/in-gst-2026.2.0.json`. Tick a box only with its proof (test names, counts, screenshots). Local gate before every push: `CARGO_INCREMENTAL=0` clippy on `apps/core` and `tests-container` with `-D warnings`, the counted default suite, the DB cases on a private Postgres (`LEDGERMIND_TEST_PG_HOST`), the container suite through `scripts/run-suite-counted.py` (Docker required; the probe is fail-closed), the no-float check `rg -n '\bf(32|64)\b'` over touched money modules, and web or mobile checks where touched. One cargo process at a time. Push only when the owner says so.

- [ ] 0. Spec (requirements, design, tasks) reviewed by the owner, including "Review resolutions" and "Owner decisions (defaults taken)" in `design.md`.

## Slice 1: schema and provenance stamping

- [x] 1.1 New migration `m2026MMDD_000NNN_document_tax_determination.{rs,sql}` (next free number at build time) registered in `migrations/tenant_template/src/lib.rs`: widen `commercial_line_taxes.jurisdiction` to `VARCHAR(63)`; add provenance, `tax_source`, `book_tax_amount`, `book_currency` columns and index; add `tax_source` (incl. `NOT_DETERMINED`), `determined_tax_code`, `tax_reason`, `tax_determination` and the override-reason constraint to `commercial_lines_v2`. No guard function replaced; module DDL left byte-identical. (5.2, 5.6)
- [x] 1.2 `rows::insert_line_tax`, `rows::insert_line`, `rows::list_lines`, `LineTax`, `DocumentLine`: write and read the new columns; new lines written `NOT_DETERMINED`. (5.1)
- [x] 1.3 Issue step 7: pure FX conversion computed once before the loop; stamps jurisdiction, registration, code id, pack, version, direction, HSN/SAC and category from the loaded code and item, book amount and currency. (5.1)
- [x] 1.4 `posting::tax_line_meta` writes the `expand_taxed_entry` keys and an explicit `reverses`; `posting::effective_reverses`; `load_journal_mirror` writes `!effective_reverses(original)`. (5.3, 5.5, 7.3)
- [x] 1.5 Tests: Property 1, Property 2, Property 3 (pre-migration harness with `Migrator::up(&tx, Some(k))`), Property 15, in `tests/tax_determination_db.rs` and `tests-container/tests/tax_determination.rs`; `schema_diff.rs` and existing suites green unchanged.

## Slice 2: tax report

- [x] 2.1 `tax::service::tax_report_tx`; signed amounts and base (explicit marker, else posting side); `jurisdiction` column and filter. (7.3)
- [x] 2.2 `GET /api/v2/finance/reads/tax/report` in `api/v2/tax.rs` (`READS`, route, `tax:read`); `taxReport` in `packages/api-client/src/tax-v2.ts`. (7.1)
- [x] 2.3 Tests: Property 4 (invoices, bills, notes and voids, pre-phase metadata shapes voided after the migration, a foreign-currency document, two registrations, generated date ranges); Copilot report tool regression; capabilities inventory count. (7.2, 7.4)

## Slice 3: pack model and input accounts

- [ ] 3.1 `ComponentTemplate.input_account_role`, `TaxComponentSpec.input_account_number`, validation (declared ASSET role), materialization; `pack::declares_rate_selection`. (6.1, 6.2)
- [ ] 3.2 `documents::tax::load_tax_code_settled` (direction substitution for non-legacy lines; legacy lines through `load_tax_code`); `recalculate` and `drafts::preview` use it; `expand_taxed_entry` uses the input account for `INPUT` and writes `reverses: false`. (6.3, 2.10)
- [ ] 3.3 Tests: Property 5, Property 6 (generated descriptors), tax-runtime-packs P1/P3 extended; DB/container with a test pack declaring input roles: a bill posts to the input account; a legacy draft bill does not.

## Slice 4a: resolver, provider rules, pure core

- [ ] 4a.1 `tax::registrations::Resolver` with `resolve`, `resolve_for`, `outside_scope_for`, `determining`, `active_codes`; `resolve_tx`, `resolve_tax`, the `tax/resolve` read and the Copilot tool keep their shapes. (2.1, 1.7)
- [ ] 4a.2 `IndiaGstProvider`: SEZ as export on `OUTPUT` only; `TaxProvider::outside_scope` with `supplier_not_charging_gst` and `import_outside_document_tax` on `INPUT`. (2.5, 2.8)
- [ ] 4a.3 New `documents/determine.rs` pure core: `place_of_supply`, `narrow`, `settle` (incl. carry kinds and `NotEngaged`); fixture `apps/core/tests/fixtures/in-gst-2026.2.0.json`. (1.3 to 1.7, 2.2 to 2.8)
- [ ] 4a.4 Tests: Property 7, Property 8, Property 9, Property 10, Property 11 (unit proptests); `tax/resolve` and Copilot `resolve_tax` regression.

## Slice 4b: determination on every draft path

- [ ] 4b.1 `LineTaxIntent` on `DraftLineSpec`, `HeaderTaxIntent` on `DraftSpec`/`UpdateDraftSpec`; decoders in `api/v2/specs.rs` (omitted from `draft_payload` when absent); every struct literal site listed in the design updated. (3.1, 3.7, 3.9)
- [ ] 4b.2 `load_document_facts`, `for_draft`; `create_draft`, `update_draft` and `insert_draft_line` settle every line; header-only updates that change party, place of supply or tax date re-settle saved lines in place. (1.1, 1.2, 1.8, 1.9, 3.2 to 3.5, 3.9)
- [ ] 4b.3 `insert_header_draft` writes `detail`; `update_draft_header` merges `detail`. (3.7, 3.9)
- [ ] 4b.4 Corrections: `ORIGINAL` by `source_line_ref` on draft and update; components and accounts from the original's line-tax rows; tax date set on `correct` and `cancel_replace`. (2.9, 6.7, 1.8)
- [ ] 4b.5 Derived drafts: quote conversion carries choices and reasons; recurring carries template codes; source labels where a reason is needed; expense-claim bills source-attested `MANUAL`; AI tool literal compiles with `Default`. (2.11)
- [ ] 4b.6 Audit notes per document (`tax_determination:<header_id>`). (3.6)
- [ ] 4b.7 `commercial/preview_totals` returns source, determined code, reason, candidates, other codes, place of supply, supply, jurisdiction, tax date, engagement and `stale`; api-client types. (1.9)
- [ ] 4b.8 Tests: Property 14, Property 16, Property 20, Property 21 (DB and container); drafts for intra, inter, export, SEZ, unregistered and overseas supplier bills, unknown category, override without and with reason, POS override on create and via header-only update, tax date change.

## Slice 5: issue enforcement, registration refusal and snapshot

- [ ] 5.1 Issue step 2b `determine::verify_for_issue` before number allocation on every issue path. (4.1 to 4.5)
- [ ] 5.2 `payables.bill.register` refuses unresolved lines. (4.7)
- [ ] 5.3 Line-tax rows and journal metadata carry supply, place of supply and tax source from determination; snapshot carries per-line determination, tax date and `determination_version`; issue audit note `tax_issue:<header_id>`. (5.1, 5.3, 5.4, 3.6)
- [ ] 5.4 Tests: Property 12, Property 13; container acceptance against the fixture pack (Maharashtra GSTIN; Maharashtra and Karnataka customers; `gst-18` item; USD export; Karnataka supplier bill to 1430; debit note on a pre-upgrade bill on the payable account; credit note; void; report equals line-tax book sums to the paisa). Existing suites green unchanged. (4.6)

## Slice 6: AI draft tools

- [ ] 6.1 `ar.draft_invoice` and `ap.draft_bill`: optional `catalog_item_id` and `tax_reason`; `tax_override` and `tax_item_chosen` facts; `amount` and readable preview from settled codes; override without reason refused at staging; approver display names item, category and changes; tool catalog regenerated. (3.8)
- [ ] 6.2 Tests: Property 17 in `tests-container/tests/finance_copilot_reach_tools.rs`; `copilot_evals.rs::cases()` for determined, overridden, item-chosen and unresolved drafts.

## Slice 7: web

- [ ] 7.1 `features/suite/lineTax.ts` (labels, refusal sentences incl. dates, rates in words). (8.2)
- [ ] 7.2 `LineTaxSection`, `TaxChoiceDialog`, `PlaceOfSupplyRow`, `TaxDateRow` on Radix primitives; mounted on the invoice review page and, until registration, the bill review page (read-only after); issue and post errors mapped to sentences with "Choose a tax code" and "Review tax for <date>". (8.1, 8.2)
- [ ] 7.3 India slab categories in the item screen suggestions. (8.3)
- [ ] 7.4 Tests: Property 18; component tests for loading, empty, error, not determined, determined, overridden, manual, no tax, original, unresolved, stale, registered-bill read-only and refusal states; lint at zero warnings, `tsc`, Prettier; token check returns nothing; screenshots at 375px and 1280px in light and dark, including the dialogs. (8.5)

## Slice 8: mobile

- [ ] 8.1 Invoice review screen: per-line tax and source in text; candidate choice for unresolved lines through `commercial.document.update`; refusals in words with a pointer to the web app. (8.4)
- [ ] 8.2 Tests: Property 19, jest, `npx tsc --noEmit`, `npx expo export --platform android`. (8.5)

## Slice 9: bundle `in-gst 2026.2.0`

- [ ] 9.1 Move the fixture to `tax/packs/in-gst.json` (`2026.2.0`: input roles 1410/1420/1430, `input_account_role` on every component, slab `item_category` lists on intra- and inter-state codes, notes); delete the fixture and point tests at the bundle. (6.4, 8.6)
- [ ] 9.2 Registrations screen: the Upgrade dialog states both changes and the accounts it creates. (6.5)
- [ ] 9.3 Tests: Property 6 and Property 9 against the bundle; bundled parity; DB/container: upgrade from `2026.1.0` (accounts created, determination engaged, earlier bill journal byte-identical, its debit note on the payable account); an un-upgraded `2026.1.0` registration stays `NOT_DETERMINED`.

## Slice 10: other bundled pack revisions

- [ ] 10.1 `eu-vat`, `uk-vat`, `gcc-vat` (`VAT_RECOVERABLE` 1400), `au-nz-gst` (`GST_RECOVERABLE` 1400), `us-sales-tax` (templates `direction: OUTPUT`), all `2026.2.0`, none with category rules. (6.6)
- [ ] 10.2 Tests: Property 6 per pack; bundled parity; container: `uk-vat` upgrade then a bill's VAT on 1400 with lines `NOT_DETERMINED`; a `us-sales-tax` registration resolves no `INPUT` candidates and an explicit code on a bill still posts as today; Property 20 for each pack.

## Slice 11: verification

- [ ] 11.1 Full gate (both clippy manifests, counted default and container suites, golden parity, `schema_diff.rs`, no-float check, web and mobile checks).
- [ ] 11.2 End-to-end browser run on a local stack per `design.md` slice 11, including a backdated invoice resolved through "Review tax for <date>", with screenshots.
- [ ] 11.3 Roadmap Phase 5 progress updated in `docs/roadmap/2026-11-ai-run-suite.md`; tax-runtime-packs requirement 2.4 and party-item-data requirement 5.5 marked fulfilled.

## Progress log

### 2026-11-20: slice 1, schema and provenance stamping (branch `feat/lane-tax`)

Built: migration `m20261120_000300_document_tax_determination.{rs,sql}` (number 000300, the first of this lane's range; registered last in `migrations/tenant_template/src/lib.rs`; no guard function replaced, module DDL untouched, no new table so `schema_diff.rs` is unchanged). `rows::insert_line` writes every new line `NOT_DETERMINED` with the determination record `{"reason": "no_determining_registration"}`; `rows::list_lines` reads the four new line columns; `rows::insert_line_tax` writes the stamp and book amount and currency; new `rows::list_line_taxes` reads the rows back (used by the tests, and by slice 4b for `ORIGINAL` components). New `documents/stamp.rs` holds `LineTaxStamp` (built from the line, its loaded `TaxCode` and its item's HSN/SAC and category) and `load_item_tax_facts`. `issue.rs` computes the pure FX conversion once, right after `recalculate`, uses its component amounts as the book amounts on the tax rows and its `calc` for the journal plan, and sets the journal id on the same conversion after commit (the second conversion is gone). `posting::build_issue_plan` takes the stamps; `tax_line_meta` writes `code, component, direction, base_amount, line_seq, rate, jurisdiction, registration_id, code_id, pack_id, pack_version, supply, place_of_supply, tax_source` and an explicit `reverses` (true for credit and debit notes); `posting::effective_reverses` is the single rule; `load_journal_mirror` writes `reverses = !effective_reverses(original)` through the pure `mirrored_tax`.

Proof (private Postgres 16 and the Docker container suite, same case bodies in `tests/support/tax_determination_cases.rs`; 100 generated cases each, deadline-free, `tests/tax_determination_db.rs` and `tests-container/tests/tax_determination.rs`): `p1_stamp_fidelity` (Property 1: invoices, bills, quotes, and the credit or debit note correcting them, against a real `in-gst` registration plus hand-made codes, with and without items), `p2_jurisdiction_width` (Property 2: every bundled jurisdiction and generated ids up to 63 characters), `p3_forward_only_migration` (Property 3), `p15_exact_money_end_to_end` (Property 15, INR and USD documents). Unit: `finance::commercial::documents::{posting,stamp}::tests` (10) and `finance::fx::issue::tests` (2). Existing container suites green unchanged: `finance_documents` 6, `finance_corrections` 14, `finance_payables` 19, `finance_receivables` 19, `finance_fx` 10, `finance_posting` 20, `finance_expenses` 8, `finance_projects` 13, `finance_settlements` 13, `finance_procure_to_pay` 14, `party_item_data` 15, `tax_runtime_packs` 5, `schema_diff` 1. Clippy with `-D warnings` clean on `apps/core` (`--features ocr`) and `tests-container`; `cargo fmt --check` clean.

Deviations from the design, and findings:
- **Property 3 harness.** The kernel cannot write the old column set, and an issued document needs its journal, open item and evidence, so rows are not hand-written with raw SQL. The generated documents are created through the real kernel, the tenant's two document tables are then put back into their pre-migration shape (the columns, constraint and index this migration adds dropped, `jurisdiction` narrowed to `VARCHAR(2)`, the `seaql_migrations` row deleted), the fingerprint (keyed JSON of every row of the four tables) is taken, `tenant_template_migration::Migrator::up(&tx, Some(1))` applies the pending migration, and the fingerprint is compared; then issued documents are voided and corrected and drafts issued. This proves the same thing (the migration rewrites no row and the old rows keep working) with real journals; it does not exercise a schema migrated step by step.
- **Foreign-currency posting bug found by Property 15 and fixed.** `fx::issue::convert_line` converted a line's tax and each of its components as independent legs, so a multi-component code (CGST + SGST) at a rate that rounds the legs differently built a control leg one unit away from the tax lines and the issue failed with `UNBALANCED_POSTING` (for example 5375233.0044 against 5375233.0043). A taxed line's functional tax and gross now follow the sum of its converted components (`fx/issue.rs`, unit tests in the same file); untaxed lines are unchanged. Without this the book amounts stamped on the tax rows could not equal the journal's.
- `supply` and `place_of_supply` on the tax rows and journal lines are read from the line's determination record (`supply`, `place_of_supply` keys) and stay empty until slice 4b writes them; the snapshot keys of requirement 5.4 belong to slice 5 (tasks 5.3) and are not added here, so the issued snapshot digest of every document is unchanged.
- The API wire row of a document line (`RowJson for DocumentLine`) is unchanged; slice 4b exposes the new line fields through `commercial/preview_totals`.
- `tests-container/Cargo.toml` gains the dev-dependency `proptest = "1.9.0"` (same requirement as `apps/core`), `tests-container/Cargo.lock` follows, because the shared case file drives real proptest runners.
- `expand_taxed_entry` is untouched: its explicit `reverses: false` belongs to slice 3 (tasks 3.2).

### 2026-11-20: slice 1 review fixes (branch `feat/lane-tax`)

- **Void mirror proven against a real database (task 1.4, requirements 5.5, 7.3).** Reviewers found the `load_journal_mirror` rule covered only by pure unit tests. `void_mirror_negates_the_marker` (`tests/support/tax_determination_cases.rs`, run by `tests/tax_determination_db.rs` and `tests-container/tests/tax_determination.rs`) now issues an invoice and a bill carrying a registered code (`GST18`, pack and registration) and a hand-made one (`HA18`), corrects each with a credit or debit note, and voids all four documents. It reads the original and void journals back from `book_journal_lines` and checks per line: accounts equal and debit and credit swapped, every attribution key except `reverses` identical, original marker equal to the posting rule for its kind, void marker its negation, the pair netting to zero by marker, and every account netting to zero across both journals. The whole run repeats with the original's `reverses` key removed from its journal lines, which exercises the inferred-marker path (legacy shape) end to end. This is an example case, not a numbered Property. Checked as a regression test by flipping the negation in `mirrored_tax`: the case failed on the invoice void with the unnegated marker.

### 2026-11-20: slice 2, tax report signed amounts and jurisdiction (branch `feat/lane-tax`)

Built: `tax::service::tax_report_tx(tx, range, &TaxReportFilters)` with the old `tax_report(registry, ctx, range, registration_id)` kept as a thin wrapper, so the Copilot `tax_report` tool and its schema are unchanged. On an activated tenant each journal tax line carries a sign, `-1` when it reverses earlier tax (the explicit `reverses` key, else the posting side: output tax debited, input tax credited; the SQL form of `posting::effective_reverses`) and `+1` otherwise, and the collected, paid and taxable base figures are signed sums. The base counts once per taxed line, signed by the line's most negative component, so a zero-amount component cannot flip it. Rows gain `jurisdiction` (null when none is known). Both the `registration_id` and the new `jurisdiction` filter are optional and combine. New read `GET /api/v2/finance/reads/tax/report` (`start` and `end` required, `YYYY-MM-DD`, inclusive, `end` not before `start`; gate `tax:read`; added to `READS`, so the capabilities report lists it) and `taxV2Api.taxReport` with the `TaxReport`, `TaxReportRow` and `TaxReportQuery` types in `packages/api-client`.

Proof: `p4_report_reconciles_with_document_tax` (Property 4, 100 generated cases, deadline-free; `tests/support/tax_determination_cases.rs`, run by `tests/tax_determination_db.rs` on a private Postgres and by `tests-container/tests/tax_determination.rs` on Docker). Each case issues 1 to 3 generated invoices or bills over a date spread (some in USD at a generated rate, under a second registration), corrects some with a credit or debit note, voids some documents and notes on later dates, and puts some documents and notes back into the pre-phase journal shape (no marker, registration, jurisdiction or provenance keys) before they are voided. The expectation is built from the documents' own line-tax book amounts as requirement 7.4 states, never from the journals, and is compared with the report for a generated range, the whole year, each registration, each jurisdiction, a registration with the wrong jurisdiction and an unknown jurisdiction, checking the exact money (four-decimal strings, totals equal to the sum of rows, net equals collected minus paid), the jurisdiction column and that the `IN` and `GB` filters partition the unfiltered rows. A mutation check (inference from the posting side switched off) made it fail, so the pre-phase path is exercised. Also: `copilot_tax_report_tool_nets_credit_notes` (the tool's shape, a credit note and the void of that note by date, an unknown registration, a reversed range refused), `report_reads_tax_postings_before_activation` (the not-yet-activated lane), `v2_tax_report_read_is_mounted_gated_and_validated` in `api_v2_surface.rs` (listed in the capabilities report, validation, `tax:read` gate), and the api-client test for the query and exact strings. Existing suites green unchanged: `tax_determination` 8, `api_v2_surface` 10, `tax_runtime_packs` 5, `finance_documents` 6 (container); `tax::`, `api::v2`, `copilot::tools` lib tests 90; api-client vitest 67. Clippy with `-D warnings` clean on `apps/core` (`--features ocr`) and `tests-container`; `cargo fmt --check` clean on `apps/core`.

Deviations from the design, and findings:
- **Dates are accounting dates, not posting time.** `book_journal_lines.posted_at` defaults to `NOW()` (the commit time), so the old report on an activated tenant filtered by when a row was written, not by the document's date. Requirement 7.4 asks for the accounting date, so the canonical source now filters on `book_journal_lines.accounting_date`, both ends inclusive. A tenant that has not been activated still reads `tax_postings` by its posting time (UTC date), as before.
- **A line without a jurisdiction takes its code's.** Journals posted before slice 1 carry no `jurisdiction` key, while newer ones for the same code do, so grouping by code would have split the jurisdiction filter's partition. The canonical source joins `tax_codes` (code is unique per workspace) and uses the snapshot's jurisdiction first, the code's second. Registration attribution is not back-filled: a pre-phase line has none and is left out of a registration-filtered report, as before.
- The Copilot `tax_report` tool takes no `jurisdiction` argument yet (the design adds the filter at service level and the v2 read), which keeps the tool catalog unchanged; its rows now carry `jurisdiction` and signed amounts.
- `TaxReport` has no registration or jurisdiction echo; the caller already knows what it asked for.
