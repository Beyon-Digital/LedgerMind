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

- [ ] 1.1 Re-check preconditions A1 to A6 against `main`; record each gap and which slice absorbs it in the Progress Log.
- [ ] 1.2 `ComponentTemplate.offset_account_role`, `TaxComponentSpec.offset_account_number`, `TaxCode::charge_basis()`; validation (offset declared, only on reverse-charge templates, required on reverse-charge input templates, no inclusive reverse-charge template).
- [ ] 1.3 `AppliesWhen.home_scheme`, `ResolveContext`/`RuleFacts.home_scheme`, one clause in `rule_applies`; vocabulary validation.
- [ ] 1.4 `rcm-rule` rows and `tax/rcm.rs::reverse_charge` (pure); `IndiaGstProvider::outside_scope` lifts unregistered-supplier input when reverse charge applies.
- [ ] 1.5 ITC rule and composition-rate `REPORTING_MAP` rows; `tax/itc.rs::evaluate` (pure, `ELIGIBLE`/`INELIGIBLE`/`UNREVIEWED` plus `blocked`).
- [ ] 1.6 Store export and assembly of the new keys.
- [ ] 1.7 New bundled `in-gst` version: RCM payable roles, `reverse_charge: false` and `home_scheme: [regular]` on supplier templates, RCM input slab codes, `RCM-OUT`, `BOS0`, RCM rules, ITC rules, composition rates, `approximate: true`, source references.
- [ ] 1.8 Tests: Property 1 (round trip), Property 2 (narrowing and uniqueness), Property 3 (pinned registrations, DB), and a unit test for each validation refusal.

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
- [ ] 4.3 Calculator: self-assessed bucket on lines and document; `reverse_charge_inclusive` refusal; baseline equality for inputs with no reverse charge.
- [ ] 4.4 Migration `line_tax_charge_basis`; insert the new columns at issue.
- [ ] 4.5 Posting pair for reverse-charge components (debit `INPUT`, credit `OUTPUT`, `charge_basis`); issue guard `reverse_charge_mixed`.
- [ ] 4.6 Bill entry and review: reverse-charge label, self-assessed amount, override dialog with reason; tests; screenshots.
- [ ] 4.7 Tests: Property 7 (unit proptest against the baseline calculator), Property 8 (DB, issue and void), golden parity unchanged.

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
