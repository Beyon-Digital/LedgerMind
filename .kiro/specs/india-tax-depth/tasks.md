# India tax depth tasks (roadmap Phase 5d)

The spec comes first, then fourteen slices. Each slice is its own branch off `main`, and slices merge in order (S1 to S14). Before every push, run the local gate:
- clippy for `apps/core` and `tests-container` with `-D warnings`;
- the counted default and container suites (`scripts/run-suite-counted.py`);
- web lint at zero warnings, typecheck and tests;
- golden parity and `schema_diff.rs`.

Run one cargo process at a time, with `CARGO_INCREMENTAL=0`. Push only when the owner says so. Tick a box only when its proof exists.

Every slice that adds a migration adds it as a NEW file numbered at build time (next free after `main`) and registers it in `migrations/tenant_template/src/lib.rs`. New tables go on the `schema_diff.rs` extra-table list. Container fixtures need no extra step, because `pool_tenant` provisions the full template (`tests-container/tests/finance_harness/fixtures.rs:158-170`).

Every slice with UI:
- read `/Users/jai/.agents/DESIGN.md` and `/Users/jai/.agents/skills/frontend-design-spec/SKILL.md` first;
- use only Radix-based primitives from `@finops/ui/primitives`: `EntityPicker` for searchable choice, `Dialog` for confirmations, and no hand-rolled combobox or checkbox;
- use token classes only (the ADR-0012 token check returns nothing);
- build all states;
- take screenshots at 375px and 1280px, in light and dark.

Every slice that adds a read or command appends its cases to the Property 24 table (from S2) and its commands to `PHASE_5D_COMMANDS` for Property 25 (from S3).

- [x] 0. Spec (requirements, design, tasks), written before code; revised after adversarial review (see design.md "Review resolutions").

## S1. Pack depth data (requirements 1.1 to 1.6, 4.7)

- [x] 1.1 Re-check preconditions A1 to A6 against `main`; record each gap and which slice absorbs it in the Progress Log.
- [x] 1.2 `ComponentTemplate.offset_account_role`, `TaxComponentSpec.offset_account_number`, `TaxCode::charge_basis()`; validation (offset declared, only on reverse-charge templates, required on reverse-charge input templates, no inclusive reverse-charge template).
- [x] 1.3 `AppliesWhen.home_scheme`, `ResolveContext`/`RuleFacts.home_scheme`, one clause in `rule_applies`; vocabulary validation.
- [x] 1.4 `rcm-rule` rows and `tax/rcm.rs::reverse_charge` (pure); `IndiaGstProvider::outside_scope` lifts unregistered-supplier input when reverse charge applies.
- [x] 1.5 ITC rule and composition-rate `REPORTING_MAP` rows; `tax/itc.rs::evaluate` (pure, `ELIGIBLE`/`INELIGIBLE`/`UNREVIEWED` plus `blocked`).
- [x] 1.6 Store export and assembly of the new keys.
- [x] 1.7 New bundled `in-gst` version: RCM payable roles, `reverse_charge: false` and `home_scheme: [regular]` on supplier templates, RCM input slab codes, `RCM-OUT`, `BOS0`, RCM rules, ITC rules, composition rates, `approximate: true`, source references.
- [x] 1.8 Tests: Property 1 (round trip), Property 2 (narrowing and uniqueness), Property 3 (pinned registrations, DB), and a unit test for each validation refusal.

## S2. HSN/SAC dictionary, classify command, upsert history (requirements 2.1 to 2.8)

- [ ] 2.1 `tax/hsn/dictionary.json` with version and source note; loader, `validate_code`, `search`.
- [ ] 2.2 `uow::current_grant()` accessor; `classification::provenance` (approver and policy decision id from the approval and its preview row).
- [ ] 2.3 Migration `catalog_item_classifications` (append-only trigger, `writer`, `approval_id` check).
- [ ] 2.4 Shared `classification::record`; `catalog::upsert` locks, applies the dictionary check, and appends history on change.
- [ ] 2.5 Command `commercial.catalog.classify`: suite router, authority row, capabilities inventory, effect, idempotency, tax-category check against the pinned pack, refusal of model fields without a grant.
- [ ] 2.6 Reads `tax/hsn-search`, `tax/unclassified-items`, `tax/item-classifications`.
- [ ] 2.7 Web Items: HSN/SAC `EntityPicker` with descriptions, "Unclassified" filter, history list, empty and error states; component tests; screenshots.
- [ ] 2.8 Tests: Property 4 (unit proptest), Property 5 (DB, both writers interleaved), Property 24 created (DB, case table with this slice's reads and commands), refusal cases. The decision row stays `Planned` until S3.

## S3. AI-suggested classification (requirements 3.1 to 3.6)

- [ ] 3.1 `reach/tools/classify.rs` (`items.classify`): closed schema, decimal confidence, version read by the tool, facts, observe, readable preview.
- [ ] 3.2 Register the tool; grant group `items` to the AR and AP specialists.
- [ ] 3.3 Read tool `search_hsn_sac` (`tax:read`).
- [ ] 3.4 Decision row `commercial.catalog.classify` → `Offer`; regenerate `reach/catalog.txt`.
- [ ] 3.5 Eval cases in `copilot_evals.rs::cases()`: held under each shipped preset, held under an allow-everything set, refused under a deny set with no approval, refused invalid code, refused unknown key.
- [ ] 3.6 Tests: Property 6 (DB plus gate, every effect including DENY), Property 25 created (`PHASE_5D_COMMANDS`, reach coverage), normalisation fixed-point unit test.

## S4. Reverse charge and draft tax inputs (requirements 4.1 to 4.8)

- [ ] 4.1 `TaxInputsSpec` with `reverse_charge`; `DraftSpec`/`UpdateDraftSpec.tax_inputs`; `insert_draft_header` and `update_draft_header` write `detail` (merged with 5c's `place_of_supply`); decoders in `api/v2/specs.rs`; `draft_payload`; api-client types.
- [ ] 4.2 Determination passes the reverse-charge fact (`rcm::reverse_charge` plus the override) to the resolver.
- [x] 4.3 Calculator: self-assessed bucket on lines and document; `reverse_charge_inclusive` refusal; baseline equality for inputs with no reverse charge.
- [x] 4.4 Migration `line_tax_charge_basis`; insert the new columns at issue.
- [x] 4.5 Posting pair for reverse-charge components (debit `INPUT`, credit `OUTPUT`, `charge_basis`); issue guard `reverse_charge_mixed`.
- [ ] 4.6 Bill entry and review: reverse-charge label, self-assessed amount (done, web and mobile, with the three refusal sentences); override dialog with reason and screenshots still open.
- [x] 4.7 Tests: Property 7 (unit proptest against the baseline calculator), Property 8 (DB, issue and void), golden parity unchanged.

## S5. Input-credit eligibility (requirements 5.1 to 5.7)

- [ ] 5.1 Evaluation at issue for payable-side kinds when the pinned pack declares ITC rules; debit-note mirroring through `source_line_ref`; account branch in the issue plan.
- [ ] 5.2 Migration `line_tax_itc_eligibility`; frozen columns written at issue; `itc_eligibility` in the tax metadata.
- [ ] 5.3 Tax report: `paid` counts only `ELIGIBLE` or unmarked rows; additive `input_not_creditable`.
- [ ] 5.4 `DraftLineSpec.itc_override` stored in line `detail`; decoder; preview returns per-line eligibility.
- [ ] 5.5 Bill review: per-line eligibility text with icon, override dialog with reason, "not checked: upgrade" note; tests; screenshots.
- [ ] 5.6 Tests: Property 9 (unit proptest plus a DB report case), Property 10 (unit, every draft tool's normalised payload against the allow-list, plus DB override freeze).

## S6. GST facts, seller details, UQC (requirements 11.1 to 11.4)

- [ ] 6.1 Migration `gst_document_facts` (seller details revisions, `units_of_measure.gst_uqc`, frozen facts table with `counterparty_treatment` and `line_facts`).
- [ ] 6.2 Command `tax.registration.save_details` (decision row `Exclude`).
- [ ] 6.3 `UomInput.gst_uqc` with the closed UQC list; command `commercial.uom.set_gst_uqc` under `row_version` (decision row `Exclude`).
- [ ] 6.4 Facts written at issue for India-registered documents; read `tax/document-facts`; pre-phase documents flagged.
- [ ] 6.5 Taxes page seller details and e-invoice declaration; units UQC `Select`; tests; screenshots.
- [ ] 6.6 Tests: Property 20 (DB).

## S7. Composition scheme (requirements 6.1 to 6.5)

- [ ] 7.1 Migration `tax_registration_schemes`; `scheme_on`.
- [ ] 7.2 Command `tax.registration.set_scheme`: `FOR UPDATE` on the registration, back-dating refusal including unstamped documents, depth-version requirement, gate, authority, inventory, decision row `Exclude`.
- [ ] 7.3 Issue takes `FOR SHARE` on each named registration; determination passes `home_scheme` on outward lines only; issue guards `composition_tax_charged` and `composition_inter_state`; forced `INELIGIBLE` input; `BILL_OF_SUPPLY` facts title.
- [ ] 7.4 Read `tax/composition-liability` with the stated quantisation.
- [ ] 7.5 Taxes page: scheme history, change dialog, liability for a quarter; "Bill of supply" on invoices; tests; screenshots.
- [ ] 7.6 Tests: Property 11 (DB, including the concurrent case with harness barriers), Property 12 (unit proptest).

## S8. Withholding pack type (requirements 7.1 to 7.6)

- [ ] 8.1 `tax/withholding/` descriptor, section schema, validation, `determine` (pure).
- [ ] 8.2 Meta `pack_type`; catalog split; `enable_tx`/`upgrade_tx` branch (roles only, TAN check).
- [ ] 8.3 Bundled `tax/packs/in-tds.json` with both Act numberings by date, source references, `approximate: true`.
- [ ] 8.4 Migration `party_withholding_profiles`; command `tax.withholding.party_profile.save` (decision row `Exclude`).
- [ ] 8.5 Reads `tax/withholding-sections`, `tax/withholding-party`, `tax/withholding-ytd` (including the not-assessed list).
- [ ] 8.6 Taxes page lists withholding registrations by type; party record withholding section; tests; screenshots.
- [ ] 8.7 Tests: Property 13 (DB), Property 14 (unit proptest).

## S9. TDS on bills (requirements 8.1 to 8.8)

- [ ] 9.1 `tax_inputs.withholding` (types, decoders, draft validation); preview with threshold, catch-up suggestion and not-assessed list.
- [ ] 9.2 Migration `document_withholdings` (table with `amount >= 0`, plus AP settlement-kind widening); `SettlementKind::Withholding`.
- [ ] 9.3 Issue: `withholding_exceeds_document` refusal; a row for every bill naming a section; leg without `tax`; `WITHHOLDING` settlement and allocation; deterministic ids.
- [ ] 9.4 `payables::allocations::reverse` refuses `withholding_irreversible`.
- [ ] 9.5 `payables::withholding::on_document_voided` in `void_document`: mirror `void-withholding`, reverse the allocation, release consumption (a no-op until S10).
- [ ] 9.6 `ap.draft_bill` optional `withholding_section` emitting only `tax_inputs.withholding.section`; eval case.
- [ ] 9.7 Bill entry and review: section `Select`, computed amount, net payable, catch-up `Dialog` with "Apply catch-up"; PreparePage shows the net outstanding; tests; screenshots.
- [ ] 9.8 Tests: Property 15 (DB sequence including generic reverse attempts and close), Property 16 (DB replay), regression of `finance_payables.rs` and `finance_documents.rs`.

## S10. Withholding on payments and receipts (requirements 9.1 to 9.6)

- [ ] 10.1 `RecordSpec.withholding`; vendor advance journal; refusal on targeted payments; customer receipt TDS receivable journal.
- [ ] 10.2 Migration `payment_withholdings` (insert-only table with `UNIQUE (payment_id)`, `payment_withholding_events`, AR settlement-kind widening); `SettlementKind::Withholding` on receivables; `receivables::allocations::reverse` refusal.
- [ ] 10.3 Advance offset in bill determination with `CONSUMED` events; void releases them.
- [ ] 10.4 Payment reversal (`REVERSED` event, AR allocation reversal, `advance_withholding_consumed` refusal) and correction (`corrected_withholding`).
- [ ] 10.5 Receipt page "Customer deducted TDS"; new "Record vendor advance" page; tests; screenshots.
- [ ] 10.6 Tests: Property 17 (DB), Property 18 (DB sequence proptest with voids and reversals), regression of `finance_settlements.rs` and `finance_receivables.rs`.

## S11. TCS on invoices (requirements 10.1 to 10.3)

- [ ] 11.1 `tax_inputs.collection`; invoice draft preview.
- [ ] 11.2 Issue: `COLLECT` row, collection leg without `tax`, open item and schedule include the collected amount; void mirrors the leg.
- [ ] 11.3 Invoice entry and detail TCS rows; tests; screenshots.
- [ ] 11.4 Tests: Property 19 (DB), regression of the receivables lane.

## S12. E-invoice export (requirements 12.1 to 12.5)

- [ ] 12.1 `tax/export/json_writer.rs` (no `f64` path; lint test that the module never names `f64`).
- [ ] 12.2 `tax/export/einvoice.rs` builder over the frozen facts and `line_facts`; validation; schema version constant checked against the official INV-01 schema; golden fixtures per supply type.
- [ ] 12.3 Reads `tax/einvoice` and `POST reads/tax/einvoice-batch`.
- [ ] 12.4 Issued document action "Download e-invoice JSON" with issues in words; tests; screenshots.
- [ ] 12.5 Tests: Property 21 (unit proptest), Property 22 (unit proptest), Property 27 (DB, export before and after editing the party, items and units).

## S13. E-way bill export (requirements 13.1 to 13.4)

- [ ] 13.1 `tax/export/ewaybill.rs` builder, transport input validation, threshold flag; version constant checked against the official bulk schema; golden fixtures.
- [ ] 13.2 `POST reads/tax/ewaybill`.
- [ ] 13.3 Transport details `Dialog` and download on invoices and bills; tests; screenshots.
- [ ] 13.4 Tests: Property 23 (unit proptest plus a DB determinism case).

## S14. Surfaces and verification (requirements 14.1 to 15.4)

- [ ] 14.1 `indiaControlsVisible` predicate used by every new web control; add `fast-check` `3.23.1` (exact pin, as `packages/ui/package.json:58`) to `apps/web` devDependencies; Property 26 (fast-check, at least 100 runs) plus component tests.
- [ ] 14.2 Mobile read-only rows on bill review, invoice detail and receipt screens; `npx tsc --noEmit`, `npx jest`.
- [ ] 14.3 Final check of the Property 25 table against the router: `reach_coverage`, `api_v2_surface`, capabilities inventory counts.
- [ ] 14.4 End-to-end scenario in the browser against a local stack: RCM bill from an unregistered supplier, a bill with blocked credit and one not reviewed, a TDS bill voided, a vendor advance with TDS offset by a bill, a customer TDS receipt, and e-invoice and e-way bill downloads.
- [ ] 14.5 Roadmap Phase 5d progress section; full verification gate.

## Progress log

### 2026-11-21 S1 pack depth data

Built on branch `feat/lane-tax` after the 5c slices (the bundled `in-gst` was `2026.2.0`). The new bundled version is `in-gst 2026.3.0`.

**Preconditions A1 to A6, checked against the code at HEAD** (no gap, nothing for a later slice to absorb):
- A1 present: drafts determine the code from the item's category, the party's treatment and the place of supply (`documents/determine.rs`, through the pinned registration's resolver), with an audited manual override.
- A2 present: line tax rows and journal tax metadata carry `registration_id` and `jurisdiction` (5c slice 1).
- A3 present: migration `000300` widened `commercial_line_taxes.jurisdiction` to `VARCHAR(63)`.
- A4 present: components carry `input_account_role`, and bills post recoverable tax to the input accounts (5c slice 3; `with_input_accounts`).
- A5 present: the HSN/SAC and tax category are stamped on the tax rows (5c slice 1).
- A6 present: `rows::update_draft_header` takes a `detail_patch` merged key by key (5c). Slice 4 still adds `tax_inputs` to it.

**Built.** Offset roles and `offset_account_number` with `TaxCode::charge_basis()`; `home_scheme` on `AppliesWhen`, `ResolveContext` and `RuleFacts`; the pure `tax::rcm::reverse_charge` and `tax::itc::evaluate` (reusing `gst::ItcEligibility`); `rcm_rules`, `itc_rules` and `composition_rates` on the descriptor, stored as `REPORTING_MAP` rows and rebuilt on assembly; `IndiaGstProvider::outside_scope` lifts an unregistered supplier only when reverse charge applies; `in-gst 2026.3.0` (approximate, roles `CGST_RCM_PAYABLE` 2115, `SGST_RCM_PAYABLE` 2125 and `IGST_RCM_PAYABLE` 2135, codes `RCM5`, `RCM18`, `RCM-IGST5`, `RCM-IGST18`, `RCM-OUT` and `BOS0`, three reverse-charge rules, four section 17(5) rules, four composition rates). The `2026.2.0` descriptor is kept as `tests/fixtures/in-gst-2026.2.0.json`. No migration. Properties 1 and 2 are unit proptests in `tax/store.rs` and `tax/provider.rs`; Property 3 is the DB case `p3_pinned_registrations_survive_a_new_india_version`, and the case `the_depth_upgrade_names_its_accounts_and_chooses_reverse_charge` proves the upgrade end to end.

**Deviations, all minimal:**
- **Row keys use a dot, not a colon.** Registry row keys are lowercase slugs (`finance/extensions/manifest.rs`), so the rows are `rcm-rule.<key>`, `itc-rule.<key>` and `composition-rate.<category>` (one row per window, the window being the row's own).
- **`RCM-OUT` and `BOS0` carry no `supply` rule.** `supply: domestic` means intra-state or unknown in `rule_applies`, so an inter-state or export sale would resolve no template and Property 2(b), "exactly one template for every known supply", would be false. Without it each resolves on every supply, and the issue guards of slice 7 refuse a composition sale that is inter-state by name.
- **Determination is wired in this slice, not slice 4 or 7.** Without it every sale and purchase under the new version resolved several templates (supplier slab, `RCM*`, `BOS0`) and was unresolved. `determine::determine` asks `rcm::reverse_charge` over the pinned version's rules (slice 4 adds the person's override on top) and passes `home_scheme: regular` on outward lines, because no registration can record another scheme yet (slice 7 replaces this with `scheme_on`). Both happen only for a version that lists reverse-charge rules, so older versions resolve and record exactly as before; the depth version also records `reverse_charge` and `home_scheme` on the line's determination record. `ResolveRequest.home_scheme` was added for this; the `tax/resolve` read passes none.
- **An item with no HSN/SAC is not a notified service.** A `sac_prefix` key matches only a known code, so the fact stays known once the category is (design section 1: "always known when the item category is known"). An unknown category, party treatment or direction that a rule names still gives no answer. The bundled rules name both a SAC prefix and the `gst-5` and `gst-18` slabs, the only slabs that have a reverse-charge purchase code, so a reverse-charge line always has a template.
- **Bundled rules were written from the statutes, not checked against the portal.** There was no network access in this build. They are `approximate: true`, each cites its section or notification, and no section 9(4) rule is bundled (the notified list could not be confirmed, and a goods key would be needed). The owner review that clears the flag should check each rule, the SAC prefixes and the composition rates.
- **Property 1 does not yet cover withholding sections** (requirement 7.1); they join the test in slice 8.
- **Property 3 lives in `tests/support/tax_determination_cases.rs`** (run by `tax_determination_db.rs` and `tests-container/tests/tax_determination.rs`) because it reuses that suite's pinned-registration helpers. Later slices create `india_tax_depth_db.rs` for their cases.
- **Requirement 1.6 in the UI.** India is now `approximate`, so the enable dialog says rates are bundled defaults to check against current law (it used to say "base rates only").
- **Existing 5c tests moved with the bundle:** assertions of `2026.2.0` for a fresh India registration are `2026.3.0`, and the upgrade from `2026.1.0` now also creates 2115, 2125 and 2135.

**For slice 4.** Until its calculator and posting land, a line determined to a reverse-charge code (a notified service such as goods transport, SAC 9965) calculates and posts like a supplier-charged code. Slice 4 must land before this lane merges.

### 2026-12-25: slice 4, calculator and posting (4.3, 4.4, 4.5, 4.7)

The gap above is closed. A line on a reverse-charge code now keeps its tax out of what the supplier is owed and posts it as a self-assessment.

- **Calculator** (`documents/calc.rs`): `CalculatedLine` gains `charge_basis` and `self_assessed`, `TaxComponentCalc` gains `offset_account_number`, `CalculatedDocument` gains `self_assessed_total`. A reverse-charge line has `tax = 0` and `gross = net`. An inclusive reverse-charge line is refused (`reverse_charge_inclusive`). `CALC_VERSION` is unchanged: a document with no reverse-charge code calculates exactly as before.
- **Currency conversion** (`fx/issue.rs`): a reverse-charge line's converted components stay self-assessed. Before, the functional gross was rebuilt from the component sum and would have owed the supplier the tax again.
- **Posting** (`documents/posting.rs`): each reverse-charge component posts two lines, a debit to its offset account (`INPUT`) and a credit to its reverse-charge payable (`OUTPUT`), both marked `"charge_basis": "REVERSE_CHARGE"`. The control line stays the supplier gross. A debit note mirrors both. A component with no offset account (possible only on a hand-made code) falls back to the tax receivable role.
- **Issue** (`documents/issue.rs`, `rows.rs`, migration `m20261225_000406_line_tax_charge_basis`): tax rows freeze `charge_basis` and `offset_account_number`; the snapshot adds `charge_basis`, `self_assessed_amount` and each component's offset account on reverse-charge lines only. `documents/tax.rs` reads the offset account back for an ORIGINAL line, so a debit note against a reverse-charge bill mirrors the self-assessment (it used to drop the offset and would have taken the tax off accounts payable).
- **Refusals**: `reverse_charge_mixed` at issue (a reverse-charge line beside a line whose supplier charges a non-zero tax; untaxed and zero-tax lines may sit beside it), `reverse_charge_inclusive` from the calculator, and `reverse_charge_on_sale:<ordinal>` when a reverse-charge purchase code is put on a sale by hand (the spec was silent; it would have left the receivable short).
- **Read and clients**: `commercial/preview_totals` gives each line's `charge_basis` and `self_assessed` and the document's `self_assessed_total` (the Copilot read registry is regenerated). Web shows "Reverse charge" with the amount on the line and its own row under the totals, outside "Total due"; mobile words the line the same way; the three refusals have sentences in `packages/api-client/src/line-tax.ts`.
- **Tests**: Property 7 in `tests/finance_document_math.rs` (256 cases, against the supplier-charged twin as the baseline); Property 8 and a worked bill (1,000 freight: carrier owed 1,000, 90 + 90 self-assessed, mixed bill refused) in `tests/support/tax_determination_cases.rs`, run by `tax_determination_db.rs` (36 cases passed) and registered in the container suite. Core unit tests 1,131 passed; clippy clean on both crates. The container suite's two new cases were compiled, not run.

**Still open in slice 4.** 4.1 and 4.2: the person's override (`tax_inputs.reverse_charge {value, reason}`) is not built; determination already passes the pack's own reverse-charge fact, so a line is on reverse charge exactly when a pack rule says so. 4.6: the override dialog and screenshots. Not covered by any slice-4 task and left as they were: requirement 4.3's "no tax line" for the outward `RCM-OUT` code (it posts a 0.0000 line), the registration-time mixed check in `payables/bills.rs`, the Copilot's `tax_by_code` wording (reads "tax 0.0000" for a reverse-charge draft), the document render, and `tax/service.rs` `expand_taxed_entry` for hand-entered journals.

### 2026-12-25: slice 4, a person's override and the registration check (4.1, 4.2), written, awaiting CI

Nothing in this entry has been compiled or run: Rust runs on GitHub CI only. The boxes stay open until it passes.

- **Input**: `tax_inputs: {reverse_charge: {value, reason}}` on `commercial.document.create` and `commercial.document.update`. An absent key keeps what is stored, `null` removes one key and `tax_inputs: null` removes them all. An unknown key is refused (`unknown_field`, field `tax_inputs`).
- **Where it is stored** (deviation from design section 4a): inside the header's existing `detail.tax` object, beside the place-of-supply override, not in a second `detail.tax_inputs` object. The tax object already has one writer, one patch rule and a resettle trigger.
- **Refusals**: `reverse_charge_reason_required` (under 10 characters), `tax_input_person_only:reverse_charge` (a service principal, or any command running under an act grant, which is how a model's proposal runs even after approval; read through the new `uow::current_grant()`), `reverse_charge_requires_pack_upgrade` (the pinned version lists no reverse-charge rules).
- **Determination** uses the person's answer in place of the rules' and records `reverse_charge_source: "person"` and `reverse_charge_by_rule` on the line. The issue re-check uses the same stored answer. The draft's audit note gains a `reverse_charge` entry.
- **Registration**: `payables.bill.register` refuses `reverse_charge_mixed`.
- **Tests**: `draft_tax` and `tax_wire_tests` unit tests; DB cases `a_person_overrides_reverse_charge_with_a_reason` and `an_older_pack_refuses_a_reverse_charge_answer`. `cargo test --test tax_determination_db reverse_charge`; `cargo test --lib tax_wire_tests draft_tax payload_tests`.

### 2026-12-25: slice 2, classification server part (2.1, 2.2, 2.4 to 2.6, 2.8), written, awaiting CI

- **Dictionary** (`tax/hsn.rs`, `tax/hsn/dictionary.json`): all HSN chapters, the 31 four-digit SAC groups, and 34 common HSN headings, described in our own short words. The full four-digit heading list was not available offline and was not guessed, so the file says `headings_complete: false` and a goods code whose chapter exists is accepted. **Deviation from requirement 2.2** until the owner supplies the full list; setting the flag turns the strict check on. Property 4 tests both.
- **Provenance** comes from `uow::current_grant()` (added with slice 4): approver from the last approval step, policy decision from the approval's `policy_versions`.
- **Migration** `m20261225_000436_catalog_item_classifications` (append-only). `approved_by_id` is text, because a policy decider is not a person's id.
- **Upsert** checks the code only when the code or the kind of item changes, so a rename never fails over a code stored earlier.
- **Command** `commercial.catalog.classify` and reads `tax/hsn-search`, `tax/unclassified-items`, `tax/item-classifications`. A classification that changes nothing succeeds, writes no history and keeps the version. The reads are also Copilot reads through the generated registry, which gives slice 3 its `search_hsn_sac` (3.3).
- **Tests**: Property 4 in `tax/hsn.rs`; Property 5, the refusals, the reads and Property 24 (created) in `tests/support/india_tax_depth_cases.rs`, run by `cargo test --test india_tax_depth_db` and the container suite. The shared fixture item `ITEM-B` was a service with a goods code, which is now refused, so it carries SAC `998313`.
- **Open**: 2.7 (web).

### 2026-12-25: slice 5, input credit server part (5.1 to 5.4, 5.6), written, awaiting CI

- **Decision** in the new `documents/input_credit.rs`, stamped on `LineTaxStamp.credit` before the tax rows, snapshot and journal are written, so all three say the same thing. `tax::itc::evaluate` is unchanged.
- **Posting**: input tax that is `INELIGIBLE` or `UNREVIEWED` is debited to the line's own account. `commercial_line_taxes.account_number` still names the component's input account; `itc_eligibility` says it was not used.
- **Mirroring** covers any line that names a line of the document it corrects, so cancel-and-replace keeps the original's answer as a debit note does. A line's own override comes first.
- **Migration** `m20261225_000437_line_tax_itc_eligibility`. `itc_unevaluated` is `JSONB`, not `TEXT[]` (no array decoding in this crate's row helpers).
- **Override** `itc_override: {outcome, reason}` on a draft line, stored in the line's `detail`. Refusals: `itc_override_reason_required:<n>`, `itc_override_on_sale:<n>`, `tax_input_person_only:itc_override`, and `itc_override_requires_pack_upgrade:<n>` at issue (the spec was silent; dropping the answer would have posted the opposite).
- **Reads**: `commercial/preview_totals` gains `input_credit` per line and `tax.input_credit_checked`; the tax report gains `input_not_creditable` and `total_input_not_creditable`.
- **Consequence to know**: every bundled rule names an HSN/SAC prefix, so under the depth pack a purchase line with no item, or an item with no code, is `UNREVIEWED` and its tax becomes cost (requirement 5.2). That includes quick expenses and expense claims, whose lines name no item.
- **Tests**: Property 9 (`tax/itc.rs`), Property 10 (`reach/tools/mod.rs`), DB cases `tax_that_is_not_a_credit_becomes_cost` and `an_older_pack_decides_no_input_credit` (`cargo test --test india_tax_depth_db credit`).
- **Open**: 5.5 (web).

### 2026-12-25: slices 6 and 7, GST facts and composition, server part (6.1 to 6.4, 6.6, 7.1 to 7.4, 7.6), written, awaiting CI

- **Migrations** `m20261225_000438_gst_document_facts` and `m20261225_000439_tax_registration_schemes`. `place_of_supply` may be null: a code chosen by hand on a line with no known place states none, and it is not guessed.
- **Facts** (`documents/gst_facts.rs`) are written for every posting document one of whose lines was taxed, or determined not taxable, under an India GST registration, so a bill from a composition supplier has them too. `supply_type` is judged from the workspace's records on both sides; a purchase from abroad reads `EXPWOP`, because the closed list has no import. `DEXP` is never produced: nothing in the party record says a supply is a deemed export.
- **Seller details** (`tax/gst_details.rs`) are saved over the revision the person saw (`expected_revision`). The bundled unit code list holds the 45 codes; the owner should check it against the portal's list.
- **Deviation from 6.3**: a unit's GST code is set only by `commercial.uom.set_gst_uqc`, not when the unit is created. One writer is enough and no existing caller changes.
- **Scheme** (`tax/scheme.rs`): only documents still `ISSUED` stop a back-dated change, so a person who chose the wrong scheme can void, change it and issue again. An export under composition is refused as `composition_inter_state`. A credit note under composition for a sale made under the regular scheme is refused (`composition_tax_charged`), as requirement 6.2 says for any outward line; the owner may want that case eased.
- **Input credit** under composition ignores rules, originals and overrides; an override there refuses the issue (`itc_override_under_composition:<n>`).
- **Liability**: a quarter is a calendar quarter (`2026-Q2` is April to June). Each document counts at the rate of its own date. Turnover in another currency is counted in `foreign_currency_documents`, never converted.
- **Reads**: `tax/document-facts`, `tax/registration-details`, `tax/registration-scheme`, `tax/composition-liability`, `tax/units`.
- **Tests**: unit tests in the three modules, Property 12 in `tax/scheme.rs`; Properties 11 and 20, the concurrent race and the refusals in `india_tax_depth_cases.rs`; Property 24 extended. The race uses `tokio::join!`, not the harness barriers, so it also runs outside the container suite.
- **Open**: 6.5 and 7.5 (web).

### 2026-12-25: slice 8, the withholding pack type, server part (8.1, 8.2, 8.4, 8.5 in part, 8.7), written, awaiting CI

- **No rates are bundled (8.3 is open).** Neither this spec nor any existing pack states a TDS or TCS section, rate or threshold, and they are not to be made up. `tax::withholding::bundled_packs()` is empty, so no workspace sees a withholding pack yet. When the owner supplies a reviewed list, add it as `apps/core/src/tax/packs/in-tds.json` and name it in that function; the seed path, the enable path and the tests are ready. `apps/core/tests/fixtures/withholding-sample.json` shows the format with numbers that are plainly not law.
- **Deviation from design section 8**: sections live on `PackDescriptor` (`pack_type`, `withholding_sections`) instead of a second descriptor type. The registry, pinning, seeding, enable and upgrade paths then serve both types unchanged, and a pack of one type that holds the other's data is refused. Sections are stored as `TAX_RATE` rows as the requirement says.
- **Thresholds**: a document exactly at a threshold is withheld on ("below" is the test in requirement 8.2). A section with one threshold asks only that one. The owner's reviewer should confirm both against the Act, which speaks of amounts "exceeding" a figure.
- **Certificates** apply only when the whole base fits what is left of the limit; a base is never split between two rates.
- **PAN** is the party's own identity, else the one inside its GSTIN.
- **Reads** `tax/withholding-sections`, `tax/withholding-party`. `tax/withholding-ytd` comes with slice 9, whose table it sums.
- **Tests**: Property 14 in `tax/withholding/mod.rs`; Property 1 extended; Property 13 and the profile case in `india_tax_depth_cases.rs`; Property 24 extended.
- **Open**: 8.3 (rates), 8.6 (web).

### 2026-12-25: slice 9, TDS on bills, server part (9.1 to 9.5, 9.8), written, awaiting CI

- **Draft input** `tax_inputs.withholding`: `{section, catch_up_base?}` or `{none_reason}`. A program or a model may name a section; a catch-up and "none applies" are a person's (`tax_input_person_only:catch_up_base`, `...:withholding_none`). A draft is refused for another kind of document (`withholding_on_bills_only`), without a registration (`withholding_not_enabled`) and for a section that is not one for bills on its date (`withholding_section_not_in_force:<section>:<date>`).
- **Kernel** `documents/withholding.rs`: `assess` runs for the preview and the issue alike. The row is written after the leg and the settlement, because it is insert-only and names both. The party's row is locked, so two bills of one supplier cannot both miss the other in the year's total.
- **Payables** `payables/withholding.rs`: `apply` at issue, `release` at void; both generic reverses refuse a `WITHHOLDING` allocation (`payments.allocation.reverse` refuses it before it reaches the lane). A bill whose payable was already closed by hand cannot be voided while it withholds (`payable_already_closed`).
- **Certificates** are chosen by the server: the one that runs out first among those with room for the whole base. The optional `certificate_number` input of the design is not there.
- **Foreign currency**: a bill in another currency than the books refuses a section (`withholding_foreign_currency`); the spec was silent and a rate would have had to be chosen.
- **Cancel and replace** carries the original's section onto the replacement.
- **Migration** `m20261225_000441_document_withholdings` adds `party_id`, `accounting_date`, `financial_year` and `rate_source` to the design's columns, so the year is one indexed read.
- **Reads** `tax/withholding-ytd`, `tax/document-withholding`; the bill preview gains `tax.withholding`.
- **Tests**: Properties 15 and 16 and the threshold, catch-up and certificate case in `india_tax_depth_cases.rs`.
- **Open**: 9.6 (`withholding_section` on `ap.draft_bill` and its eval case), 9.7 (web). `advance_offset` stays 0 until slice 10.

### 2026-12-25: slice 10, tax on payments and receipts, server part (10.1 to 10.4, 10.6), written, awaiting CI

- **Shape** (deviation from design section 10): the payment is recorded by `payments::record` exactly as any other, for the cash that moved, and the tax is a journal leg and a `WITHHOLDING` settlement source of its own in the same transaction (`settlements/withholding.rs`). The design put the tax inside the payment's own settlement, which would have made `payment_records.unapplied_amount` larger than the payment and broken the match with the bank line. Requirements 9.1 and 9.3 hold across the two journals.
- **Vendor advance**: the person states the cash; the advance is the cash and the tax together, and the tax is the rate on that whole. Below a threshold nothing is frozen, because the bill counts in full when it comes.
- **Offset**: when a bill issues, tax already withheld on its advances moves to it, `DR` accounts payable and `CR` vendor advances, oldest first, and settles that part of the bill. `amount` on the bill's row is what the bill withheld itself; `advance_offset` is the rest. The year counts an advance's base only beyond the bill being assessed, so the same money is not counted twice.
- **Reversal**: refused as `advance_withholding_consumed` while a bill uses the advance's tax, else the leg is mirrored, the source ends and a `REVERSED` event is appended. **Correction** carries the tax forward unless `corrected_withholding` is sent (`null` drops it).
- **Voiding an invoice** frees a customer's withheld amount like any credit: it stays as an open `WITHHOLDING` source until the receipt is reversed.
- **Routes**: `payments.payment.record` and `payments.receipt.record` take `withholding: {section, withheld_amount?, certificate_ref?}`; `corrections.payment.correct` takes `corrected_withholding`. The service functions without tax keep their signatures.
- **Migration** `m20261225_000442_payment_withholdings`.
- **Tests**: Properties 17 and 18 and a worked advance in `india_tax_depth_cases.rs`; the offset plan's unit test.
- **Open**: 10.5 (web).

### 2026-12-25: slice 11, TCS on invoices, server part (11.1, 11.2, 11.4), written, awaiting CI

- **Input** `tax_inputs.collection: {section}`, a person's input on an invoice only (`collection_on_invoices_only`). The preview gains `tax.collection` with the amount and `total_due`.
- **Issue** works the amount out before the due schedule, so the schedule and the open item are the gross and the collection together; the receivables lane now reads its amount from the schedule row, which was always the gross before. The leg posts after the item exists. Voiding mirrors it through the same hook as a bill's.
- **Not changed**: the customer's PDF and page (`documents_out`) print the invoice's own gross and say nothing of the collection. They are another session's files; until they show it, a customer sees less than the due schedule asks for.
- **Tests**: Property 19 in `india_tax_depth_cases.rs`.
- **Open**: 11.3 (web).

### 2026-12-25: slices 12 and 13, e-invoice and e-way bill files, server part (12.1 to 12.3, 12.5, 13.1, 13.2, 13.4), written, awaiting CI

- **Schemas are not verified.** Neither official schema is in this repository, so the field names, enumerations, order and version constants (`einvoice::SCHEMA_VERSION` 1.1, `ewaybill::SCHEMA_VERSION` 1.0.0621) are written from the spec and general knowledge of the formats. The two golden files pin this builder's own output, not a portal's acceptance. The owner must supply both schemas before anyone uploads a file.
- **Reads** `tax/einvoice?header_id=`, `POST tax/einvoice-batch {header_ids}` and `POST tax/ewaybill {header_ids, transport}`, up to 100 documents. The file comes back as text in `payload` with its SHA-256 `digest`, so its numbers are never parsed on the way; a document that cannot be exported has `payload: null` and its problems in words. Nothing is stored, sent or changed.
- **E-way bill**: one refused document refuses the file, so a person chooses what to leave out. A bill is exported under the supplier's own number.
- **Deviations**: documents issued before the facts existed are refused with a sentence instead of being exported from current records with a warning (11.4). A debit note is refused as an e-invoice (12.1): here it is a note to a supplier, which the supplier reports, not us. A foreign-currency document is refused.
- **Not done**: the threshold flag of 13.3. No pack states a threshold, so `below_threshold` is `null`; the consignment value is returned.
- **Tests**: Properties 21, 22 and 23 in `tax/export/`, Property 27 (both exports before and after edits) and a refusal case in `india_tax_depth_cases.rs`; Property 24 covers the export. One golden file each, not one per supply type.
- **Open**: 12.4, 13.3 (web).

### 2026-12-25: client types and calls

- `packages/api-client/src/india-tax.ts` holds the types and calls for every read and command of slices 2 and 5 to 13, and the shape of `tax_inputs`, `itc_override` and the two `withholding` inputs for the screens that will send them. Export files are typed as text so nobody rounds their numbers by parsing them.
- Ran in this package: `tsc --noEmit`, ESLint and Vitest (190 passed). The shapes were read from the server's source, not from a running server.

### 2026-12-25: TCS on what the customer sees (10.4), written, awaiting CI

- The collected amount is frozen with the document's presentation facts (`collected: {section, rate, amount}`) and `DocumentView` prints it as the last entry of `taxes`, `TCS 1% (section ...)`, with `total` as what is due. The PDF, the public page and the email read that one view, so none needed a change of its own, nor did the web client. Reminders and the payment request already used the open item.
- A statement splits an invoice's line in two, the invoice and the tax collected with it, and names a customer's own TDS as "Tax deducted by you".
- ADR-0019 says how TCS is rounded: one more tax, `r(c)`, inside `subtotal + taxes + rounding = total`.
- Issuing refuses `document_does_not_show_what_is_due` when the document would show another total than the open item. It checks only invoices that collect.
- **Tests**: Property 28 (database) and two PDF and statement cases in `documents_out/pdf/tests.rs`.

### 2026-12-25: a cancelled document is not exported, written, awaiting CI

- A voided document was already refused, with the code of a draft. It now has its own, `cancelled`, and says to cancel an uploaded file on the portal too. The e-way bill answers the same.

### 2026-12-25: slice 3 and 9.6, what the assistant may propose, written, awaiting CI

- **`items.classify`** (`reach/tools/classify.rs`) runs `commercial.catalog.classify`, always held for a person. The person reads the item, the old and new codes with their descriptions, the category, the tax a sale would carry today, the confidence and the reason. The item's version is read by the tool and bound to the approval. A code of the wrong kind, a category no active GST registration can use and a change that changes nothing are refused in words.
- **Granted to the general chat profile only** (deviation from 3.2, which names the receivables and payables desks). Both desks' capability ceilings lack `party:write`, which the command needs, and desks also run without a person present. Widening them is the owner's decision.
- **`undo`** is a sentence, not "classify the item again": the registry refuses a tool whose undo is its own command.
- **3.3** needs no new tool: the generated read `tax.hsn-search` is already offered.
- **9.6**: `ap.draft_bill` takes `withholding_section`, a name only, checked against the sections in force when it is staged, with the policy fact `withholding_chosen`.
- **Tests**: Property 6 (database: six policy sets, held, refused and approved), Property 25 (`api/v2/reach_coverage.rs`), Property 10 extended to the section, a database case for the section, the tool's own unit tests, and one eval case for bad arguments. The eval workspace has no GST registration, so the held, approved and denied evals of 3.6 are Property 6 instead of eval cases.

### 2026-12-25: 13.3, the e-way bill threshold flag, server part, written, awaiting CI

- A tax pack may state `ewaybill_threshold: {amount, source_ref}`, stored as the row `ewb-threshold`. The export compares each consignment with the threshold of the pack version the registration is pinned to and answers `below_threshold` true, false, or `null` when the pack states none. No bundled pack states one, so today it is always `null`; setting it needs a new `in-gst` version.
- The value must be exceeded for an e-way bill to be needed, so a consignment of exactly the threshold is reported as below it.

### 2026-12-25: the e-invoice against the official schema, written, awaiting CI

- **Source**: `EINVOICE_SCHEMA.xlsx` from the "Bulk IRN Generation" section of `https://einvoice1.gst.gov.in/Others/BulkGenerationTools`, read on 25 December 2026 (SHA-256 `19a9faab...3b29`). Its types, lengths, ranges, patterns, enumerations and required lists for the six objects we write are in `apps/core/tests/fixtures/einvoice-inv01-rules.json`, and every payload of Property 21 and one document of each kind is checked against them.
- **Changed to meet it**: the file is a list; document numbers are capitals and do not begin with `0`, `/` or `-`; names, addresses and places have at least 3 characters; an export needs the buyer's address and place; a buyer in a special economic zone has state and place of supply 96; a service code has at most 6 digits; at most 1,000 lines; reverse charge only on B2B; phone numbers are digits; a negative round-off becomes a document discount. The batch read also returns one file of everything that can be exported.
- **Differences left**, for the owner to judge before anybody uploads: the workbook calls its version 1.01 in the attribute list and 1.1 in the sample (we write 1.1); its `RefDtls` requires period dates at a level where its own sample does not have them (we leave the period out); a unit price is cut to 3 decimals, so quantity times price can miss the line's amount by more than the rupee the portal allows; an export without payment of tax carries rate 0, where the portal asks for the IGST rate; the portal takes only documents dated today or yesterday, which we do not check; the PIN and state match and the GSTIN's status are the portal's to check.
- **E-way bill**: `docs.ewaybillgst.gov.in` refused the request, so the bulk schema is still unverified. The transport rules follow the portal's "e-way bill by IRN" workbook (`EWAY_BILL_SCHEMA.xlsx`): document numbers in capitals, and by ship a vehicle number is enough.
- **Withholding rates**: no `in-tds.json`. The pages that state the rates and thresholds of sections 393 and 394 of the Income-tax Act 2025 (`incometaxindia.gov.in`) refused the request, and the pages that opened state none that can be used. The 2025 Act applies when the earlier of credit and payment is on or after 1 April 2026; the 1961 Act before.
