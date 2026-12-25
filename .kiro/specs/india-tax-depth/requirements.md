# India tax depth (roadmap Phase 5d)

Scope: gap C5 of [the roadmap](../../../docs/roadmap/2026-11-ai-run-suite.md), limited to what Phase 5d names: HSN/SAC with AI-suggested classification through the governed gate; reverse charge; composition scheme; input-credit eligibility rules; TDS/TCS as a withholding pack type applied on bills and payments; e-invoice (IRN payload) and e-way bill JSON export, export only. Governing decisions: [ADR-0011](../../../docs/finance-os/adr/0011-policy-bounded-ai-autonomy.md) (AI writes) and [ADR-0012](../../../docs/finance-os/adr/0012-shared-design-system-migration.md) (UI). Continues [tax-runtime-packs](../tax-runtime-packs/requirements.md) (5a, 5b) and [party-item-data](../party-item-data/requirements.md) (Phase 4: `catalog_items.hsn_sac`, `tax_category`, `parties.tax_treatment`), and builds on the Phase 5c automatic-determination spec. Returns from the books (GSTR-1, GSTR-3B, GSTR-2B reconciliation, tax periods, liability settlement) are Phase 5e and out of scope here; this phase records the facts 5e reads.

Constraints that bind every requirement:

- Money is exact `Decimal` over `NUMERIC(28,4)`, rendered through `render::format_money`; no binary float on any path, including the JSON exports (whose numbers are written as exact decimal literals).
- Every AI-originated write passes the governed gate (`finance/copilot/act_gate.rs::submit_command`, `act_gate.rs:874`) with the workspace's active policy set; payment release and marking a return filed always need a person (`act_gate::is_floor_operation`, `act_gate.rs:120`); an AI call can never edit policy, decide an approval or change tax configuration.
- Append-only history: issued documents, their lines and line taxes stay frozen (`documents/migrations/tenant.sql:115`, `:168-190`); every correction is forward-only (void, credit/debit note, cancel-and-replace, new pack version, new revision row). New tables arrive only as new tenant-template migrations; no applied migration is edited.
- Tenant isolation through `db::routing`; every read and command resolves the entity from the caller's binding.
- Every new command runs through `uow::execute` with a caller-owned idempotency key, its receipt and audit row written before any effect is visible, and has exactly one reach decision row (`finance/copilot/reach/decisions.rs`).
- Prepare and export only: no IRP, e-way bill or GSP API call, no filing, no live bank feed, no live payment release, no TDS return or challan submission.
- India first: every India-only control is shown only to a workspace with an India registration; other countries see no change.
- The golden parity suite and `tests-container/tests/schema_diff.rs` stay green; for documents that use none of the new features, the calculator output, issue journal plan and issued snapshot are byte-identical to today.

## Preconditions from Phase 5c

This spec assumes the 5c automatic-determination work has merged. Slice 1 re-checks each item and records any gap in the Progress Log; a missing item is built inside the 5d slice that needs it.

- **A1** Draft lines resolve their tax code from the item's `tax_category`, the party's `tax_treatment` and the place of supply through `registrations::resolve_tx` (`tax/registrations.rs:993`), with an audited manual override.
- **A2** `jurisdiction` and `registration_id` are stamped on `commercial_line_taxes` and on the journal tax metadata (today `issue.rs:357-368` and `posting.rs:242-250` pass `None`).
- **A3** `commercial_line_taxes.jurisdiction` is wider than `VARCHAR(2)` (`documents/migrations/tenant.sql:466`).
- **A4** Input tax on bills posts to an input-credit (asset) account, not to the code's payable account (today `posting.rs:215-233` posts every component to the code's own account and the bundled India pack declares only payable roles, `tax/packs/in-gst.json:9-13`).
- **A5** The HSN/SAC and tax category in force at issue are stamped on the document's tax rows (party-item-data requirement 5.5).
- **A6** Draft headers can carry a `detail` value through `commercial.document.update` (5c adds `detail.place_of_supply`; today `rows::update_draft_header`, `documents/rows.rs:351-391`, writes no `detail`). If 5c has not added it, slice 4 adds it (design §4a).

## Glossary

- **Registration scheme**: how the workspace's GST registration is taxed on a date: `REGULAR` or `COMPOSITION` (section 10 of the CGST Act), with a composition category (manufacturer, trader, restaurant, service provider).
- **Reverse charge (RCM)**: the recipient, not the supplier, owes the GST on a supply. The supplier's document carries no tax; the recipient self-assesses it.
- **Self-assessed tax**: tax the workspace owes under reverse charge on its own purchase. It is never part of what the supplier is paid.
- **Charge basis**: on a line tax row, `SUPPLIER` (ordinary) or `REVERSE_CHARGE` (self-assessed).
- **ITC eligibility**: whether input tax on a purchase line is creditable, in the vocabulary of the existing GST working papers (`tax/gst/review.rs:32-38`): `ELIGIBLE`, `INELIGIBLE` (with a `blocked` flag when the reason is a section 17(5) block) or `UNREVIEWED` (a rule that could make it ineligible could not be evaluated).
- **ITC rule**: pack data that maps known facts (item category, HSN/SAC prefix, party treatment) to an ineligible outcome, a `blocked` flag and a legal reason.
- **RCM rule**: pack data naming the notified supplies on which the recipient pays the tax (section 9(3), any supplier; section 9(4), unregistered suppliers), by direction, item category or SAC prefix and party treatment.
- **Withholding pack**: a runtime tax pack of type `withholding` whose rows are withholding sections, not tax codes. India ships one family, `in-tds`, covering TDS (deducted by the payer) and TCS (collected by the seller).
- **Section**: one withholding rule: identifier, direction (`DEDUCT` or `COLLECT`), the document and money events it applies on, rates by deductee kind and PAN status, single and aggregate thresholds, base and rounding.
- **Deductee kind**: `INDIVIDUAL_HUF` or `OTHER`, derived from the counterparty PAN's fourth character and overridable on the party's withholding profile.
- **Lower-deduction certificate**: a certificate (section 197 or its successor) that fixes a lower rate for one party and section, within a validity window and an amount limit.
- **GST document facts**: the frozen, issue-time facts an Indian export needs: supply type, place of supply, reverse-charge flag, document title, both parties' GSTINs and address snapshots, and the seller-details revision used.
- **IRN payload**: the JSON body a taxpayer uploads to an Invoice Registration Portal to obtain an IRN. LedgerMind only produces it.
- **E-way bill JSON**: the JSON a taxpayer uploads to the e-way bill portal's bulk generation tool. LedgerMind only produces it.
- **UQC**: the GST unit quantity code (for example `NOS`, `KGS`) a unit of measure maps to.

## 1. India pack data for depth

1.1 WHEN a new bundled India GST pack version is installed THEN it SHALL carry: reverse-charge payable roles for CGST, SGST/UTGST and IGST (type `LIABILITY`), next to the input-credit roles of precondition A4; reverse-charge input codes for intra-state and inter-state supplies per rate slab; an outward reverse-charge code that charges no tax; an outward bill-of-supply code for a composition taxpayer; the RCM rules of requirement 4.7; the ITC rules of requirement 5; and composition rates. Every supplier-charged code in that version SHALL state `reverse_charge: false` and, for outward supply, `home_scheme: [regular]`.

1.2 A code template's component MAY name an `offset_account_role`, used only by reverse-charge codes, that receives the self-assessed amount opposite the component's own (payable) role. Pack validation SHALL refuse an offset role that is undeclared, an offset role on a template that is not `reverse_charge: true`, a `reverse_charge: true` input template whose components lack an offset role, and a `reverse_charge: true` template priced inclusive of tax.

1.3 A determination rule MAY constrain `home_scheme` (`regular`, `composition`), the workspace's scheme as a supplier. Determination SHALL supply the scheme on the document date for outward lines only; on inward lines the fact SHALL be unknown. WHEN the fact is known THEN a template that lists other schemes SHALL NOT apply; WHEN it is unknown THEN the key SHALL remove no template (the "known facts only narrow" rule of tax-runtime-packs requirement 2.2).

1.4 WHEN a pack carries the new fields THEN they SHALL round-trip unchanged through the runtime store (export to extension config rows and assembly back), exactly as the existing fields do.

1.5 WHEN a new bundled India version is installed THEN existing registrations SHALL stay pinned to their version until a person upgrades them through `tax.registration.upgrade`, and the registration SHALL report `update available`. Issued documents SHALL keep the codes and accounts they were issued with.

1.6 Bundled India rates, RCM rules, ITC rules, composition rates and withholding sections SHALL carry source references and SHALL be marked `approximate` until an owner-reviewed pack version clears the flag; the UI SHALL say that rates are bundled defaults to check against current law while the flag is set.

## 2. HSN/SAC classification

2.1 The system SHALL ship a versioned, read-only HSN/SAC reference dictionary (HSN chapters and four-digit headings with descriptions; SAC codes with descriptions), shared by all tenants and never written at runtime.

2.2 WHEN an HSN or SAC code is stored on a catalog item THEN it SHALL be 4, 6 or 8 digits (today's rule) AND its four-digit heading (HSN) or its code (SAC) SHALL exist in the dictionary. A goods item SHALL NOT carry a SAC code (chapter 99) and a service item SHALL carry only a SAC code. A failing value SHALL be refused with a named reason.

2.3 A person SHALL be able to search the dictionary by code prefix or words and see the matching codes with descriptions.

2.4 WHEN a person or an approved AI proposal classifies an item THEN the system SHALL apply the HSN/SAC and tax category through `commercial.catalog.classify`, bound to the item's `row_version`, and SHALL append a classification history row recording the previous and new values, the origin, the approving person, the model's confidence and rationale when the origin is `MODEL`, and the command id. The origin SHALL be `MODEL` exactly when the command runs under an approved gate grant and `PERSON` otherwise; it SHALL NOT be a command input, and a direct caller sending a confidence or rationale SHALL be refused. A stale version SHALL be refused and nothing written.

2.5 The tax category chosen in a classification SHALL be one the workspace's active India registration can resolve (a category named in an `item_category` rule of its pinned pack version) or empty; any other value SHALL be refused.

2.6 A read SHALL list active catalog items with no HSN/SAC, or whose code fails 2.2 under the current dictionary, so a person (or the AI) can work through them.

2.7 Classifying an item SHALL never change any draft or issued document line; documents issued later pick up the new values through Phase 5c determination.

2.8 WHEN `commercial.catalog.upsert` changes an item's HSN/SAC or tax category THEN it SHALL apply the dictionary check of 2.2 and append the same classification history row in the same transaction (writer `UPSERT`); an upsert that changes neither SHALL append none. The item's codes SHALL always equal the latest history row's new values.

## 3. AI-suggested classification

3.1 The model SHALL have a read tool that searches the HSN/SAC dictionary, gated by `tax:read`.

3.2 The model SHALL have one write tool, `items.classify`, over `commercial.catalog.classify` only. Its arguments SHALL be the item id, the HSN/SAC code, the tax category, a confidence between 0 and 1 as decimal text, and a rationale of at most 500 characters; any other key, a float, or a model-supplied version SHALL be refused at normalisation.

3.3 WHEN the model proposes a classification THEN it SHALL pass through `act_gate::submit_command`; a policy ALLOW SHALL be upgraded to a person's approval (`Review::Always`, ADR-0011 amendment of 19 November 2026), a REQUIRE_APPROVAL SHALL be held, and a DENY SHALL be refused with no approval. In no case SHALL the classification run without a person. The proposal SHALL show the item, the current and proposed code with dictionary descriptions, the resulting tax category and the rate it would resolve to today, the confidence and the rationale, in words and never as raw JSON.

3.4 WHEN the approval executes THEN the classification history row SHALL record origin `MODEL`, the approving person and the policy decision id.

3.5 The tool SHALL be offered only to agent profiles granted the `items` group, and only in Act mode. Tax configuration commands added by this phase SHALL never be offered to a model.

3.6 The deterministic eval matrix SHALL gain cases for the tool: a held proposal under each shipped preset, a held proposal under an allow-everything custom policy, a refused proposal with an invalid code, and a refused proposal with an unknown argument.

## 4. Reverse charge

4.1 WHEN a bill line carries a reverse-charge input code THEN the calculator SHALL compute the self-assessed tax with the same engine (`tax::compute`), SHALL keep it out of the line's and the document's supplier `tax`, `gross` and `tax_total`, and SHALL keep `net_total + tax_total == gross_total` exact.

4.2 WHEN such a bill is issued THEN the line tax rows SHALL be frozen with charge basis `REVERSE_CHARGE`, and the issue journal SHALL post, per component, a debit to the offset account (the input-credit account when the line is eligible, else the line's expense account per requirement 5) and a credit to the reverse-charge payable account. The control (accounts payable) line SHALL equal the supplier gross only.

4.3 WHEN an invoice line carries the outward reverse-charge code THEN the invoice SHALL charge no tax, SHALL be recorded as a reverse-charge supply in its GST document facts (requirement 11), and SHALL post no tax line.

4.4 A document SHALL NOT mix reverse-charge and supplier-charged lines for the same supplier registration on one bill; the issue SHALL be refused with a named reason. (A supplier issues one or the other per document.)

4.5 Voiding or correcting a reverse-charge bill SHALL mirror the self-assessment lines exactly, as the existing void mirror does for every journal line (`posting.rs:260-292`).

4.6 WHEN a document uses no reverse-charge code THEN its calculation, journal plan and snapshot SHALL be byte-identical to today's.

4.7 Determination SHALL know whether reverse charge applies to each India line whose item category is known: true when an RCM rule of the pinned pack matches the line's direction, category or SAC code and party treatment; false otherwise; and a person MAY override it on the draft with a reason of at least 10 characters (a model SHALL NOT). An inward line from an unregistered supplier SHALL be outside the scope of GST (Phase 5c) only when reverse charge does not apply. Registrations pinned to a version without RCM rules SHALL behave as today.

4.8 A reverse-charge code SHALL NOT be priced inclusive of tax; a draft line overriding a reverse-charge code to inclusive SHALL be refused with a named reason.

## 5. Input-credit eligibility

5.1 WHEN a bill or debit note is issued under a regular registration whose pinned pack declares ITC rules THEN every input tax component (supplier-charged or self-assessed) SHALL be given an eligibility: a debit-note line that references an original bill line SHALL take that line's frozen eligibility; any other line SHALL be evaluated against the pinned pack's ITC rules over its known facts (item tax category, HSN/SAC, party treatment, reverse-charge flag). The outcome SHALL be `ELIGIBLE` unless a rule makes it `INELIGIBLE` or `UNREVIEWED`. WHEN the pinned pack declares no ITC rules THEN no eligibility SHALL be recorded, posting SHALL be as in Phase 5c, and the bill SHALL say that credit eligibility was not checked.

5.2 WHEN a rule could make a line ineligible but one of its facts is unknown THEN the outcome SHALL be `UNREVIEWED` with the unevaluated rule named; an unknown fact SHALL never yield `ELIGIBLE` from that rule (ADR-0011: an unevaluable safety rule cannot grant).

5.3 WHEN the outcome is `ELIGIBLE` THEN the component SHALL post to the input-credit account; WHEN it is `INELIGIBLE` or `UNREVIEWED` THEN the component SHALL post to the line's own expense (or asset) account, so it becomes cost and never a credit.

5.4 A person MAY override a line's eligibility on the draft with a reason of at least 10 characters. The override, its reason and the rule it overrode SHALL be frozen on the line tax rows at issue and audited. A model SHALL NOT be able to set or change an override (the draft tool schema excludes it).

5.5 The eligibility, `blocked` flag, rule key, reason, unevaluated rules, override flag and override reason SHALL be frozen on each input line tax row at issue so Phase 5e can build ITC tables without re-deciding them.

5.6 This phase SHALL NOT decide whether credit appears in GSTR-2B, the 180-day payment rule, later reversals or the reclass of `UNREVIEWED` credit after issue; those are Phase 5e.

5.7 The tax report SHALL count as tax paid only input components that are `ELIGIBLE` or carry no eligibility (journals posted before this phase), and SHALL show the non-creditable remainder separately.

## 6. Composition scheme

6.1 A holder of `entity:manage` with `tax:write` SHALL be able to set the scheme of an India GST registration (`REGULAR` or `COMPOSITION` with a composition category) effective from a date, through `tax.registration.set_scheme`. Scheme events SHALL be append-only; the scheme on a date SHALL be the latest event effective on or before it. An event dated on or before the latest issued document of that registration, or of any issued document of the entity that carries no registration stamp, SHALL be refused, including when an issue commits concurrently. `COMPOSITION` SHALL be refused unless the registration's pinned pack version carries the bill-of-supply code and a rate for the category.

6.2 WHILE the workspace's scheme on a document date is `COMPOSITION` THEN determination SHALL offer only the bill-of-supply outward code, the issued invoice SHALL be titled "Bill of supply" in its GST document facts, and the issue SHALL be refused (named reason) when an outward line carries a non-zero GST rate or the supply is inter-state.

6.3 WHILE the scheme is `COMPOSITION` THEN every input tax component SHALL be `INELIGIBLE` with reason `composition_taxpayer` and SHALL post to cost.

6.4 WHEN a supplier party's tax treatment is `COMPOSITION` THEN an inward line SHALL carry no GST (outside scope, Phase 5c) and the bill's GST document facts SHALL record the supplier's treatment so Phase 5e can report it.

6.5 A read SHALL compute, for a registration and a quarter, the composition tax on turnover: for each composition category, the exact sum of issued outward taxable value (net of credit notes) in the quarter times the category's rate from pack data, rounded to 4 places half-to-even, split into an SGST half truncated to 4 places and a CGST half equal to the remainder, so the halves sum exactly. Posting this liability is Phase 5e.

## 7. Withholding pack type

7.1 A runtime tax pack MAY declare `pack_type: withholding` in its meta row. Its rows SHALL be withholding sections stored as `TAX_RATE` config rows, so the extension table vocabulary (`TAX_RATE`, `RETURN_FORM`, `NUMBERING`, `PAYMENT_FILE`, `REPORTING_MAP`) does not change. Assembly SHALL validate every section and refuse unknown directions, events, deductee kinds, non-decimal or out-of-range rates, negative thresholds, inverted windows and undeclared roles.

7.2 A section SHALL declare: identifier and display name; direction `DEDUCT` or `COLLECT`; events it applies on (`BILL`, `VENDOR_PAYMENT`, `INVOICE`, `CUSTOMER_RECEIPT`); rates by deductee kind and PAN status as decimal percent text; the rate when PAN is absent; single-document and per-financial-year aggregate thresholds; the base (`TAXABLE_VALUE` or `DOCUMENT_TOTAL`); the rounding increment and mode; the account role it posts to; and an effective window, so both the Income-tax Act 1961 numbering and the Income-tax Act 2025 numbering can coexist by date.

7.3 The bundled `in-tds` pack SHALL install through the same reviewed seed path as the GST pack (`tax/store.rs::ensure_bundled_tx`), with roles for TDS payable and TCS payable (liabilities) and TDS receivable and TCS receivable (assets).

7.4 WHEN a withholding registration is enabled THEN it SHALL record the workspace's TAN as its registration number (validated as a TAN), SHALL create its role accounts where missing, and SHALL create no `tax_codes`, so a section can never be chosen as a line tax code.

7.5 A party SHALL carry an optional withholding profile, saved as append-only revisions through `tax.withholding.party_profile.save`: a deductee-kind override, a default section, and lower-deduction certificates (number, section, rate, valid from and to, amount limit).

7.6 Reads SHALL list the active sections for a date, a party's current profile, and the year-to-date base and withheld amount per party, section and financial year (including documents below the threshold, and listing the party's issued bills that named no section as not assessed).

## 8. TDS on bills

8.1 A bill draft MAY name one withholding section, or state that none applies with a reason. One section per document; a bill needing two sections SHALL be split.

8.2 WHEN a bill with a section is previewed or issued THEN the system SHALL determine the withholding deterministically: the base per the section (taxable value excludes GST); the rate from, in order of precedence, a certificate valid on the date and within its remaining limit, the no-PAN rate when the party has no valid PAN, else the deductee-kind rate; the amount rounded per the section; zero when the document is below the single threshold and the year-to-date aggregate including it is below the aggregate threshold.

8.3 WHEN a bill first takes a party's year-to-date aggregate for a section over its threshold THEN the preview SHALL list the earlier documents of that year that were not withheld and suggest a catch-up base; the catch-up SHALL apply only when the person confirms it on the draft.

8.4 WHEN a bill naming a section is issued THEN, in the issue transaction, a frozen withholding row SHALL record section, pack version, deductee kind, PAN status, certificate used, rate, base, catch-up base, advance offset and amount, also when the amount is zero. WHEN the amount is positive THEN a separate journal leg SHALL debit the payable control and credit the section's payable account, carrying no GST tax metadata, and a `WITHHOLDING` settlement source SHALL be allocated against the bill's open item for the same amount, so the outstanding amount equals the gross minus the withheld amount. A withheld amount greater than the bill's gross SHALL be refused before any write.

8.5 Voiding a bill, or cancelling and replacing it, SHALL in the same transaction mirror the withholding leg, reverse the withholding allocation and release any advance withholding the bill consumed; the TDS payable and payable control effects of the voided bill SHALL net to zero. A debit note SHALL NOT change withholding in this phase, and its preview SHALL say so.

8.6 Replaying an issue with the same idempotency key SHALL return the original receipt and SHALL create no second withholding row, journal or allocation.

8.7 The AP draft tool MAY carry an optional section; the model SHALL NOT be able to set a catch-up, a certificate, a rate, an amount, a reverse-charge override or an eligibility override.

8.8 A withholding allocation SHALL NOT be reversed by the generic allocation reverse commands; the only undo SHALL be voiding or cancelling and replacing the bill.

## 9. Withholding on payments and receipts

9.1 WHEN a person records a vendor payment on account (no bill target) with a section through `payments.payment.record` THEN the system SHALL withhold per 8.2, post bank credit for the cash amount, the section's payable for the withheld amount, and the vendor advance for their sum, and SHALL freeze a payment withholding row. Withholding on a payment with bill targets SHALL be refused (the bill withheld at issue). The web app SHALL offer this through a person-only "Record vendor advance" page.

9.2 WHEN a later bill for the same party and section is issued THEN its withholding SHALL be reduced by the not-yet-consumed withheld amount of that party's same-section advances, oldest first, so the same base is never withheld twice; each consumption SHALL be an append-only event naming the advance withholding and the bill's withholding row.

9.3 WHEN a customer receipt is recorded with an amount the customer withheld (with section and, optionally, the customer's certificate reference) THEN the system SHALL debit the TDS receivable account for that amount, allocate cash plus withheld against the targeted open items through a `WITHHOLDING` settlement source on the receivables side, and freeze a receipt withholding row.

9.4 A withheld amount SHALL be positive, exact, and never more than the targeted outstanding amount minus the cash amount; anything else SHALL be refused before any write.

9.5 Reversing a payment or receipt that carried withholding SHALL append a reversal event to its withholding and, for a receipt, reverse its withholding allocation in the same transaction; reversing a vendor advance whose withholding a bill still consumes SHALL be refused. Correcting such a payment SHALL carry the withholding forward unless the correction states otherwise.

9.6 A receivables withholding allocation SHALL NOT be reversed by the generic allocation reverse commands.

## 10. TCS on invoices

10.1 An invoice draft MAY name one collection (`COLLECT`) section. WHEN it is issued THEN the collected amount SHALL be determined per 8.2 on the section's base, frozen in the document withholding row with direction `COLLECT`, and posted in a separate journal leg debiting the receivable control and crediting the TCS payable account, carrying no GST tax metadata.

10.2 The invoice's receivable open item and due schedule SHALL include the collected amount, so the customer owes gross plus collection; voiding mirrors the leg and closes the open item as today.

10.3 TCS under GST (section 52) and TDS under GST (section 51) are out of scope.

10.4 Every surface a customer sees (the PDF, the page a link opens, the email, the payment request and the statement) SHALL show the collected amount as a line of its own and a total equal to the open item at two decimals (ADR-0019). An invoice that collects SHALL be refused at issue when its document would show another total.

## 11. GST document facts and seller details

11.1 A holder of `entity:manage` with `tax:write` SHALL be able to save the seller details of an India GST registration (legal name, trade name, address lines, place, PIN code, state code, optional phone and email) as an append-only revision through `tax.registration.save_details`. The state code SHALL match the GSTIN's first two digits.

11.2 A unit of measure MAY map to a GST UQC from a closed bundled list, set when the unit is created or, for an existing unit, through `commercial.uom.set_gst_uqc` bound to its `row_version`. The UQC, HSN/SAC and goods-or-service flag of each line SHALL be frozen in the document's GST facts at issue.

11.3 WHEN an invoice, bill, credit note or debit note is issued under an India GST registration THEN its GST document facts SHALL be written once in the issue transaction and never updated: supply type (B2B, B2C, SEZ with or without payment, export with or without payment, deemed export), place-of-supply state code, reverse-charge flag, document title (tax invoice, bill of supply, credit note or debit note), seller GSTIN and seller-details revision, counterparty GSTIN, tax treatment and address snapshot, the per-line facts of 11.2, and whether e-invoicing applies per the registration's declaration.

11.4 Documents issued before this phase have no facts row; reads and exports SHALL say so and SHALL use current records with a visible warning instead of guessing silently.

## 12. E-invoice (IRN payload) export

12.1 A holder of `tax:read` SHALL be able to download, for one issued invoice, credit note or debit note, or a selection of them, the IRN payload JSON in the schema version the exporter names, built only from the issued snapshot, the frozen line taxes and the GST document facts.

12.2 The payload SHALL carry amounts and quantities as JSON numbers written from exact decimals at the schema's precision (amounts to 2 places, rounded half-up), never through a binary float. The rounding difference between the 4-place ledger gross and the payload's total SHALL go to the round-off field, or, when it is below zero, to the document discount (the official schema takes no negative round-off), so the payload's internal sums hold exactly and its total equals the ledger gross rounded.

12.3 WHEN a mandatory field is missing or invalid (seller or buyer GSTIN for B2B, HSN/SAC per line, UQC for goods, PIN code, state code, document number longer than 16 characters) THEN the export SHALL return the list of problems in words and no payload.

12.4 Exporting the same document twice SHALL produce identical bytes and the same SHA-256 digest, also after the party, item or unit records change.

12.5 The export SHALL NOT call any portal, SHALL NOT record an IRN, and SHALL NOT change the document.

## 13. E-way bill JSON export

13.1 A holder of `tax:read` SHALL be able to download, for one or more issued invoices (outward) or bills (inward), the e-way bill bulk-generation JSON, supplying the transport details at export time (mode, approximate distance, transporter id or name, transport document number and date, vehicle number and type). Transport details are inputs, not stored.

13.2 Only goods lines (HSN outside chapter 99) SHALL be included; a document with no goods lines SHALL be refused. The consignment value SHALL be computed exactly from the frozen facts.

13.3 The export SHALL flag, without refusing, a consignment below the e-way bill threshold in the pinned pack data.

13.4 12.2, 12.4 and 12.5 apply to e-way bill exports.

## 14. Authorization, audit and AI governance

14.1 New commands and their gates: `commercial.catalog.classify` (`party:write`), `commercial.uom.set_gst_uqc` (`party:write` with `tax:write`), `tax.registration.set_scheme` and `tax.registration.save_details` (`entity:manage` with `tax:write`), `tax.withholding.party_profile.save` (`party:write` with `tax:write`). Each SHALL be added to the authority table, the capabilities inventory and the decision table.

14.2 Reach decisions: `commercial.catalog.classify` is `Offer` through `items.classify` with `Review::Always`; the other four are `Exclude` (tax configuration is a person only, as for `tax.registration.*` today). The extended inputs of `commercial.document.create`, `commercial.document.update`, `payments.payment.record`, `payments.receipt.record` and `corrections.payment.correct` SHALL NOT change those commands' existing decisions.

14.3 No path added by this phase SHALL write a ledger table, a document, an item or a party on behalf of a model except through `act_gate::submit_command`. No new operation SHALL be a floor operation; nothing in this phase marks a return filed or releases a payment.

14.4 Reads SHALL require `tax:read` (party reads `party:read`), return money as text, and never return a secret reference.

## 15. Web and mobile

15.1 The web app SHALL surface, following the shared design specification (`/Users/jai/.agents/DESIGN.md`) through `@finops/ui/primitives` and token-only Tailwind classes: classification on the Items page (search, unclassified filter, history, AI-suggested label in text with an icon); reverse-charge, eligibility and withholding on bill entry and review; withholding on receipt entry and on a person-only vendor advance page; the net outstanding after withholding on payment preparation; TCS on invoice entry; the registration's scheme, seller details and e-invoice declaration on the Taxes page; party withholding profile on the party record; the GST UQC of each unit; e-invoice and e-way bill download on issued documents.

15.2 Every India-only control SHALL render only when the workspace has an active India registration, and SHALL not flash while that is loading.

15.3 Every new view SHALL use only the shared primitives (searchable choice through the existing entity picker, confirmations through the dialog primitive; no hand-rolled combobox or checkbox) and SHALL have loading, empty, error and success states; status (eligible, not creditable, not reviewed, held for review) SHALL be text plus icon, never colour alone; money SHALL use tabular numerals; one primary action per view; screens SHALL pass review at 375px and 1280px in light and dark.

15.4 Mobile SHALL show the new facts read-only where the native app already shows the document (withholding amount, reverse-charge label, eligibility text); editing on mobile follows the Phase 3 native migration.
