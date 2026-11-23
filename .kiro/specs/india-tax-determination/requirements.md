# Automatic tax determination on documents (roadmap Phase 5c)

Scope: gap C3 from [the roadmap](../../../docs/roadmap/2026-11-ai-run-suite.md) ("No automatic determination on documents"), India first. Continues [tax-runtime-packs](../tax-runtime-packs/requirements.md) (5a/5b: runtime packs, determination rules as pack data, the `resolve` read, one setup path) and [party-item-data](../party-item-data/requirements.md) (Phase 4: party tax treatment, validated GSTINs, addresses by kind, item HSN/SAC and tax category, the item on document lines). Requirement 2.4 of tax-runtime-packs ("automatic selection on documents is Phase 5c") and requirement 5.5 of party-item-data ("the HSN/SAC and tax category in force when a document is issued are stamped on its tax rows by the tax determination of roadmap Phase 5c") are fulfilled here.

The roadmap's bullets for 5c, and where each is answered:

| Roadmap 5c bullet | Requirements |
|---|---|
| resolve the code from item category, party tax identity and place of supply via `resolve_tax`; manual override allowed and audited | 1, 2, 3, 4 |
| stamp jurisdiction and registration on `commercial_line_taxes` and journal metadata so the tax report sees document tax | 5, 7 |
| widen the jurisdiction column (`US-CA`) | 5.2 |
| input tax on bills posts to a credit/receivable account, not a payable | 6 |
| forward-only: new pack revisions and new migrations, no edits to posted history | 5.6, 6.4, 6.6, 6.7, 8.3 |

Constraints that bind every requirement: exact `Decimal` money rendered through `render::format_money`, never a binary float; every write goes through `uow::execute` (receipt, effect and audit before anything is visible); tenant isolation through `db::routing`; append-only history: an issued document, its lines, its line-tax rows, its snapshot and its journal are never updated, and every correction is a new forward document or journal; idempotency keys on every command; prepare-and-export only (no filing partner, no authority submission, no live bank feed, no live payment release); every AI write goes through the governed `act_gate` under the workspace policy (an AI call cannot decide an approval or edit a policy; issuing a document stays a person's decision); the golden parity suite and `tests-container/tests/schema_diff.rs` stay green; new columns arrive only in new tenant-template migrations; no financial `/api/v1` route is added; no new `api/v2` command is added (existing commands gain optional fields).

## Glossary

- **Determination**: the deterministic, server-side choice of a tax code (or of "no tax") for one document line, from facts about the line's item, the counterparty, the place of supply, the document's direction and tax date, and the tenant's determining registration. It never calls a model.
- **Direction**: `OUTPUT` for receivable-side documents (invoice, credit note, quote) and `INPUT` for payable-side documents (bill, debit note), from `DocumentKind::side` (`apps/core/src/finance/commercial/documents/types.rs:69`), mapped to the tax direction string at `documents/posting.rs:155-158`.
- **Determining registration**: an active registration whose pinned pack version declares at least one code template with an `item_category` rule. In this phase only `in-gst` from version `2026.2.0` is determining; no other bundled pack declares category rules, so tenants without an upgraded India registration see no behaviour change.
- **Place of supply (POS)**: the state (India: two-digit GST state code, e.g. `27`) or the country and region (elsewhere, e.g. `US` + `CA`) where the supply is taxed. India: decides intra-state (CGST+SGST) versus inter-state (IGST) versus export.
- **Home**: the tenant's own location for one registration. India: the state embedded in the registration's GSTIN.
- **Candidate**: one suggestion of the resolver for the determining registration whose `available` flag is true (an active materialized code owned by that registration).
- **Tax date**: the date determination runs for. On a draft: the draft's stored tax date (requirement 3.9) when set, else the current UTC date. At issue: the issue date (`IssueSpec.issue_date`, defaulting to the accounting date).
- **Tax source** (`commercial_lines_v2.tax_source`, new): how a line's tax was settled:
  - `DETERMINED`: determination produced exactly one candidate and the line uses it;
  - `OVERRIDE`: a person (or an AI draft under the gate) chose something other than the single determined outcome (or other than the original's code on a correction line), with a written reason;
  - `MANUAL`: determination had no single answer and a person chose a code or "no tax", or the line carries a source-attested choice (requirement 2.11);
  - `NOT_TAXABLE`: the determining registration's provider establishes that the supply is outside the tax;
  - `ORIGINAL`: a correction line that mirrors the tax (code, rates and accounts) of the issued line it corrects;
  - `UNRESOLVED`: draft-only; determination had no single answer and nobody has chosen yet. An issued line is never `UNRESOLVED`;
  - `NOT_DETERMINED`: the entity has no determining registration; the caller's code (or none) is used exactly as before this phase.
- **Legacy line**: a draft line written before this phase's migration (`tax_source` is NULL).
- **Slab category**: an item tax-category slug that names an Indian GST rate (`gst-0`, `gst-5`, `gst-18`, `gst-40`, and the pre-22-September-2025 `gst-12`, `gst-28`), plus `nil-rated` and `exempt`, which resolve to the 0% codes.
- **Input account**: the chart account recoverable (input) tax is debited to on the payable side, as opposed to the payable (output) account.
- **Book amount**: a tax amount in the book's functional currency, as posted to the journal; equal to the document-currency amount when the document is in the functional currency.

## 1. Determination facts

1.1 WHEN a line of a draft `INVOICE`, `BILL`, `QUOTE`, `CREDIT_NOTE` or `DEBIT_NOTE` is written by any path that drafts a document (`commercial.document.draft`, `commercial.document.update`, `commercial.document.correct`, `commercial.document.cancel_replace`, `receivables.quote.convert`, recurring occurrence drafting in `finance/projects/recurring.rs`, expense-claim bill drafting in `finance/expenses/claims.rs`, and the AI draft tools) THEN the system SHALL settle its tax source inside the same command transaction, before the line is written.

1.2 WHEN the entity has no determining registration THEN every new line SHALL be `NOT_DETERMINED`: the caller's tax code (or none) SHALL be used and validated exactly as before this phase, no refusal of sections 3 or 4 SHALL apply, and the line's determination record SHALL state `no_determining_registration`.

1.3 The direction SHALL be `OUTPUT` for receivable-side kinds and `INPUT` for payable-side kinds, and SHALL NOT be accepted from the caller.

1.4 WHEN a line carries `catalog_item_id` THEN the item facts SHALL be that item's `tax_category`, `hsn_sac` and `item_kind` (`GOOD` or `SERVICE`) as stored at determination time. WHEN the line has no item, or the item has no tax category, THEN the category SHALL be unknown, and an unknown fact SHALL never remove a candidate (tax-runtime-packs 2.2).

1.5 The party treatment SHALL be the party's stored `tax_treatment` (lower-cased into the determination vocabulary). WHEN it is not set and the party holds a valid GSTIN (`master_data::validate::gstin_parts`) THEN it SHALL be `registered`; otherwise it SHALL be unknown. The system SHALL NOT infer `unregistered` from a missing GSTIN.

1.6 For an India registration the place of supply SHALL be, in this order, the first one that is known:
   1. the draft's place-of-supply override (requirement 3.7);
   2. `OUTPUT`, item kind `GOOD`: the state of the party's primary `SHIPPING` address, then `BILLING`, then `REGISTERED`, then the party GSTIN's state;
   3. `OUTPUT`, item kind `SERVICE` or no item: the party GSTIN's state, then the state of the primary `BILLING` address, then `REGISTERED`; for an unregistered party with none of these, the home state (the supplier's location);
   4. `INPUT`: the home state, compared with the supplier's location (the supplier's GSTIN state, then `REGISTERED`, then `BILLING` address state).
   A party whose address country is not `IN`, or whose treatment is `overseas`, SHALL have counterparty country set to that country (in either direction). Address regions SHALL be read through `state_code_for_region`, so free text that names no state stays unknown and is never guessed.

1.7 Home and counterparty regions SHALL be computed per determining registration, in that registration's own representation (India: two-digit GST state codes), and SHALL be passed only to that registration's resolution. A region computed for one registration SHALL never be applied to another registration.

1.8 The tax date of a draft line SHALL be the draft's stored tax date when set, else the current UTC date; at issue it SHALL be the issue date. Every path that drafts and issues in one command (`commercial.document.correct`, `commercial.document.cancel_replace`) SHALL store the issue date as the draft's tax date, so the draft-time and issue-time dates are equal by construction.

1.9 Every fact used, every fact that was unknown, the candidates, the registration, its pack version, the tax date and the outcome reason SHALL be recorded on the line (`commercial_lines_v2.tax_determination`) and SHALL be readable by the draft preview.

## 2. Determination outcome

2.1 Determination SHALL use the same per-registration resolution as the `tax/resolve` read (`registrations::resolve_tx`), applied to the determining registration only, with that registration's home and counterparty regions (requirement 1.7), and SHALL consider only candidates whose `available` flag is true.

2.2 WHEN exactly one candidate remains THEN the line SHALL take that code with tax source `DETERMINED`.

2.3 Codes of non-determining registrations and hand-authored codes SHALL never be a determined outcome; they SHALL be offered as other available codes for an explicit choice (requirement 3.4). WHEN an entity has more than one determining registration THEN every line SHALL be `UNRESOLVED` with reason `ambiguous_registration` (not reachable with the bundled packs of this phase: `in-gst` has one jurisdiction and registrations are unique per pack and jurisdiction).

2.4 (Merged into 1.2.) A tenant with no active registration, or only non-determining ones, is `NOT_DETERMINED`.

2.5 WHEN the determining registration's provider states that the supply is outside the document tax THEN the line SHALL be `NOT_TAXABLE` with that provider's reason. India: an `INPUT` supply from a party whose treatment is `unregistered` or `composition` (`supplier_not_charging_gst`); an `INPUT` supply from an overseas counterparty or a party whose treatment is `sez` or `overseas` (`import_outside_document_tax`, since IGST on imports and SEZ-to-DTA supplies is paid on the bill of entry or under reverse charge, both roadmap 5d).

2.6 WHEN none of 1.2, 2.2, 2.3 or 2.5 applies THEN the line SHALL be `UNRESOLVED` with a reason naming the cause (`no_candidate`, `ambiguous:<codes>`, `missing_fact:<fact>`) and the candidate list, and the draft SHALL still be saved.

2.7 Determination SHALL be deterministic: the same facts, registrations, pack versions and tax date SHALL produce the same outcome for a line regardless of line order or of the document's other lines.

2.8 India: on an `OUTPUT` supply a party whose treatment is `sez` SHALL be classified as an export (zero-rated under LUT); a slab category SHALL select exactly one intra-state or inter-state code for any date on which that slab is in force; an export (including SEZ) SHALL select `EXP0` for any category and date.

2.9 WHEN a draft line's `source_line_ref` names a line of the issued document it corrects (a credit or debit note drafted with `original_header_id`, or a cancel-and-replace replacement) THEN the line SHALL be `ORIGINAL`, whether the line was mirrored by default or supplied by the caller, on draft and on every later update: it SHALL carry the original line's tax code, and its components (name, rate, account) SHALL be rebuilt from the original line's `commercial_line_taxes` rows, never from the current `tax_codes` row. A caller choice that differs from the original's code SHALL be `OVERRIDE` against the original's code and require a reason (3.3). Lines without such a reference SHALL be determined as in 2.1.

2.10 A legacy line SHALL be issued exactly as before this phase: its stored tax code loaded without the input-account substitution of 6.3, no determination, no new refusal.

2.11 Derived drafts SHALL carry the settled choice of their source instead of losing it or being refused:
   1. `receivables.quote.convert` SHALL carry each quote line's tax choice and reason (a `DETERMINED`, `NOT_TAXABLE`, `UNRESOLVED` or `NOT_DETERMINED` quote line carries "automatic"; an `OVERRIDE` or `MANUAL` line carries its code or "no tax" and reason; a legacy line carries its code);
   2. recurring occurrence drafts SHALL carry each template line's code, if any;
   3. WHEN a carried code would need a reason (3.3) and the source has none THEN the system SHALL supply one naming the source (`Kept from quote Q-0012 line 2`, `Kept from recurring template RENT version 3`), recorded with the principal kind like any other reason;
   4. expense-claim bills (`finance/expenses/claims.rs`) are source-attested: the counterparty is the employee or card provider, not the supplier, so their lines SHALL NOT be determined; each line SHALL be `MANUAL` with the claim line's code (or "no tax" when it has none) and the reason `From expense claim <reference>`, and SHALL never be refused by sections 2 or 3.

## 3. Choice, override and audit

3.1 A draft line MAY state an explicit tax code (`tax_code`, existing) or an explicit "no tax" (`tax_choice: "NO_TAX"`, new), and MAY carry `tax_reason` (new, 1 to 500 characters). Both new fields SHALL be omitted from the command payload when absent, so existing idempotency digests do not change.

3.2 WHEN the explicit choice equals the single determined outcome THEN the line SHALL be `DETERMINED`.

3.3 WHEN the explicit choice differs from a single determined code (or from the original's code on an `ORIGINAL` line), or is "no tax" where a code was determined, or is a code where the outcome was `NOT_TAXABLE` THEN the line SHALL be `OVERRIDE`, and the command SHALL be refused (`FORBIDDEN`, reason `tax_override_reason_required:<ordinal>:<determined>`) unless `tax_reason` is present.

3.4 WHEN the outcome is `UNRESOLVED` and the caller states a code or "no tax" THEN the line SHALL be `MANUAL`; a code SHALL be a candidate of the determining registration, an active code of another active registration, or an active hand-authored code (no `registration_id`), else the command SHALL be refused (`tax_code_not_applicable:<ordinal>:<code>`).

3.5 Any explicitly chosen code SHALL exist, be active and be in force on the line's tax date, else the command SHALL be refused naming the line and the code.

3.6 Every `OVERRIDE` and `MANUAL` line SHALL be recorded in the command's audit detail with the line ordinal, the determined outcome, the chosen outcome, the reason and the principal kind, under a key unique to the document (`tax_determination:<header_id>` at draft, `tax_issue:<header_id>` at issue), so a command that drafts or issues several documents keeps every record; SHALL be kept on the line (`determined_tax_code`, `tax_reason`); and SHALL be frozen into the issued snapshot.

3.7 A draft MAY carry a place-of-supply override (`place_of_supply`, India: a two-digit GST state code or `export`) with a required reason, on create and on update. It SHALL be validated, stored in the draft header's `detail`, used by 1.6, audited as in 3.6, and frozen at issue by the existing header guard.

3.8 WHEN an AI draft tool (`ar.draft_invoice`, `ap.draft_bill`) supplies a code that differs from the determination THEN the tool SHALL require a `tax_reason`, and the staged write SHALL carry the policy fact `tax_override: true`. WHEN the tool supplies a `catalog_item_id` THEN the staged write SHALL carry `tax_item_chosen: true`, and the approver display SHALL name the item and its tax category. The `amount` fact and the readable preview SHALL be computed from the settled codes. The write SHALL pass through `act_gate` like any other AI write. Determination itself SHALL never be an AI decision, and issuing SHALL stay `Always` (a person) as recorded in `finance/copilot/reach/decisions.rs:80`.

3.9 A draft MAY carry a tax date (`tax_date`, an accounting date), on create and on update, stored in the draft header's `detail`. WHEN a header-only update changes the party, the place-of-supply override or the tax date THEN the saved lines SHALL be re-settled with their stored choices (an `OVERRIDE` or `MANUAL` line keeps its code and reason; a `DETERMINED`, `NOT_TAXABLE` or `UNRESOLVED` line is determined again; an `ORIGINAL` line is unchanged), and a re-settled line that now needs a reason SHALL refuse the update as in 3.3.

## 4. Issue

4.1 WHEN a document is issued by any path (`commercial.document.issue`, `commercial.document.correct` at `documents/service.rs:613-616`, `commercial.document.cancel_replace` at `documents/corrections.rs:454`, `payables.bill.post` at `apps/core/src/finance/payables/bills.rs:879`, and expense-claim posting at `finance/expenses/claims.rs:1427` and `:1469`) THEN, before a number is allocated, the system SHALL check every line that is neither legacy nor `NOT_DETERMINED`.

4.2 WHEN a `DETERMINED` or `NOT_TAXABLE` line re-determined with the issue-time facts and the issue date gives a different outcome THEN the issue SHALL be refused (`tax_determination_changed:<ordinal>:<before>:<after>:<issue_date>`). Setting the draft's tax date to that issue date (requirement 3.9) SHALL re-determine with the same date and facts the issue uses, so a second issue with unchanged facts SHALL NOT be refused for the same reason.

4.3 WHEN any line is `UNRESOLVED` THEN the issue SHALL be refused (`tax_unresolved:<ordinals>`).

4.4 WHEN an `OVERRIDE` or `MANUAL` line's code is no longer active or not in force on the issue date THEN the issue SHALL be refused naming the line and code.

4.5 An `ORIGINAL` line's code SHALL exist and its original line-tax rows SHALL be readable; its effective window SHALL NOT be checked (a credit note on an invoice dated before a rate change keeps the old rate).

4.6 A refused issue SHALL leave no trace beyond its recorded FAILED receipt: no number consumed, no snapshot, no journal, no line-tax row, no open item.

4.7 `payables.bill.register` SHALL refuse a bill with any `UNRESOLVED` line (`tax_unresolved:<ordinals>`), so the declared total captured at registration (`bills.rs:229`, `:253`) always includes the settled tax.

## 5. Stamping

5.1 Every `commercial_line_taxes` row written at issue SHALL carry the code's jurisdiction, `registration_id`, `tax_code_id`, `pack_id` and `pack_version`, the line's direction, supply classification, place of supply, item HSN/SAC, item tax category and tax source, and the component's book amount and book currency. A hand-authored code SHALL leave the pack and registration columns NULL.

5.2 `commercial_line_taxes.jurisdiction` SHALL hold any registration jurisdiction id (up to 63 characters, the width of `tax_codes.jurisdiction` and `tenant_tax_registrations.jurisdiction`), including `US-CA`.

5.3 Every journal tax line a document posts SHALL carry, in its `tax` metadata, the same keys `tax::service::expand_taxed_entry` writes for a taxed journal (`jurisdiction`, `registration_id`, `code_id`, `pack_id`, `pack_version`, `rate`) plus `supply`, `place_of_supply`, `tax_source` and `reverses`, so that the tax report filtered by registration or jurisdiction includes document tax.

5.4 The issued snapshot SHALL include, per line, the tax source, determined code, reason, place of supply, tax date and the determination facts, and the snapshot digest SHALL cover them.

5.5 A void's mirrored journal SHALL carry the original's tax metadata with the reversal marker of requirement 7.3.

5.6 The migration SHALL only add nullable columns, widen `jurisdiction` and add constraints that every existing row satisfies. No existing row of `commercial_lines_v2`, `commercial_line_taxes`, `commercial_headers_v2`, `book_journal_lines` or `tax_postings` SHALL be updated by this phase, and no guard trigger function SHALL be replaced.

## 6. Input tax accounts

6.1 A pack component MAY declare `input_account_role`, which SHALL name a role the pack declares with `account_type` `ASSET`; pack assembly SHALL reject anything else with a named reason.

6.2 Materializing a code SHALL store the input role's account number on the component (`input_account_number`), resolved through the registration's `account_map`, else the role's suggested number; enabling or upgrading a registration SHALL create a missing input account exactly as for output roles.

6.3 WHEN a code is applied in the `INPUT` direction on a line whose tax source is neither legacy nor `ORIGINAL` (a bill, a debit note line, or a taxed journal line with `tax_direction: INPUT`) and its component has an input account THEN the tax SHALL be posted to the input account. WHEN the component has none THEN the posting SHALL stay on the component's account as today (the single control-account model). The `OUTPUT` direction SHALL never use the input account. Amounts SHALL not change.

6.4 The bundled `in-gst` pack SHALL gain a new version `2026.2.0` that adds the `ASSET` roles `CGST_INPUT`, `SGST_INPUT`, `IGST_INPUT` and an `input_account_role` on every component, and adds slab-category determination rules to every intra-state and inter-state code. The previous version's rows SHALL stay in every tenant's registry; registrations SHALL stay pinned to their version until a person upgrades them (tax-runtime-packs 1.6, 3.6). A registration still on `2026.1.0` is not determining, so its documents behave exactly as before this phase (1.2).

6.5 Bills already posted with input tax on a payable account SHALL NOT be changed. The registrations screen SHALL say, before the upgrade, both things it changes: "the rate is chosen from each item's tax category" and "input tax on new bills posts to separate credit accounts".

6.6 The other bundled packs SHALL gain new versions in which VAT and GST packs (`eu-vat`, `uk-vat`, `gcc-vat`, `au-nz-gst`) declare one recoverable `ASSET` role used as the input account, and `us-sales-tax` restricts its templates to the `OUTPUT` direction (vendor-charged US sales tax is part of the purchase cost; use tax is deferred). None of these revisions declares category rules, so none becomes determining.

6.7 An `ORIGINAL` line SHALL post each component to the account recorded on the original line's `commercial_line_taxes` row, so a credit or debit note, a void or a cancel-and-replace reverses tax on the same account the original posted to, regardless of any later upgrade.

## 7. Tax report

7.1 A v2 read `tax/report` (`start`, `end`, optional `registration_id`, optional `jurisdiction`) SHALL return the tax report already served to Copilot (`tax::service::tax_report`), require `tax:read`, render money through `format_money`, and add each row's jurisdiction.

7.2 WHEN document tax has been issued THEN the report filtered by its registration or jurisdiction SHALL include it.

7.3 A tax line that reverses earlier tax (a credit note, a debit note, a void's mirror of a forward document) SHALL reduce collected or paid tax instead of adding to it. New journals SHALL mark every tax line explicitly (`reverses: true` or `false`). For a tax line without the key (posted before this phase) the report SHALL infer it from the posting side (an `OUTPUT` tax debit, or an `INPUT` tax credit, reverses). A void's mirror SHALL write `reverses` as the negation of the original line's effective marker (explicit, else inferred by the same rule), so a void always nets the original to zero. Nothing posted SHALL be rewritten to achieve this.

7.4 For any set of documents issued after the migration, and any date range, the report's collected tax for a registration SHALL equal, to the 1e-4 unit, the expected collected tax computed from that registration's `OUTPUT` line-tax rows: each issued document contributes the sum of its rows' book amounts on its accounting date, positive for an invoice and negative for a credit note; each void contributes the negation of its document's contribution on the void's accounting date. Paid tax SHALL equal the same computation over `INPUT` rows (positive for a bill, negative for a debit note).

## 8. Clients

8.1 The invoice and bill review screens SHALL show, for each line, the tax code and rate in words, the tax source as text with an icon (never colour alone), the reason for any override, and for an unresolved line the sentence "Choose a tax code for this line" with the candidates; a Change action SHALL open a dialog to pick a candidate, another available code or "No tax", requiring a reason when the choice differs from the determined outcome. India workspaces SHALL also see the place of supply and its source, and the tax date, each with a Change action (place of supply requires a reason). On the bill review screen the Change actions SHALL be available only until the bill is registered; afterwards the section SHALL be read-only and say "This bill is registered. To change its tax, cancel it and enter it again." A `NOT_DETERMINED` line SHALL show its code as today, with no source label.

8.2 Refusals of sections 3 and 4 SHALL be shown as sentences naming the line, with the action that fixes them, never as raw tokens. A `tax_determination_changed` refusal SHALL offer "Review tax for <issue date>", which sets the draft's tax date to the issue date (3.9) and shows the new outcome before the person issues again.

8.3 The item screen SHALL suggest the India slab categories for an India workspace. Changing an item SHALL never change a saved draft line or an issued document; it changes the next determination.

8.4 The mobile invoice review screen SHALL show each line's tax and source, SHALL let a person choose among candidates for an unresolved line, and SHALL explain any other refusal in words with a pointer to the web app. Override with a reason, the place-of-supply override and the tax date are web-only in this phase.

8.5 Every screen SHALL follow the shared design specification (`/Users/jai/.agents/DESIGN.md`, applied through `/Users/jai/.agents/skills/frontend-design-spec/SKILL.md`): Radix-based primitives from `@finops/ui/primitives`, tokens only, one primary action per view, tabular numerals for money and rates, every state designed (loading, empty, error, disabled), full keyboard path, status never by colour alone, and screenshots at 375px and 1280px in light and dark.

8.6 No registration SHALL become determining in production before the web choice dialog, the mobile candidate choice and the AI draft-tool changes are merged (the bundled determining pack revision ships last; see the design's slice plan).

## 9. Authorization and isolation

9.1 Determination SHALL read only the caller's tenant schema and entity: its registrations, codes, parties, addresses, identities and items.

9.2 The new and extended reads SHALL require their existing scopes (`DOC_READ` for document previews, `tax:read` for the report). The extended commands keep their existing capability checks (`invoice:draft` / `bill:draft` and the existing checks of the correction, conversion, recurring and claim commands).

## Out of scope (deferred, with reason)

- Reverse charge, import of services and goods (IGST on import, SEZ-to-DTA supplies), TDS/TCS, input-credit eligibility and blocked credits, e-invoice (IRN) and e-way bill: roadmap 5d. Until then an India bill from an overseas or SEZ supplier is `NOT_TAXABLE` (`import_outside_document_tax`) and a person may override with a reason.
- HSN/SAC-to-rate lookup and AI-suggested classification: 5d. In 5c the rate comes from the item's slab category.
- Automatic determination outside India: no non-India bundled pack declares category rules, so those tenants keep today's explicit-code behaviour (`NOT_DETERMINED`). Determination engages for them when a later pack revision adds category rules; 1.6 and 1.7 already define their place of supply and regions.
- Upgrading to the category rules without the input accounts (or the reverse): `tax.registration.upgrade` always moves to the latest active version (`tax/registrations.rs:834-862`); a target-version upgrade is a registration-model change. Both changes are forward-only and the dialog names both (6.5).
- Changing tax on a bill after `payables.bill.register`: the declared total and duplicate check are fixed at registration; the existing cancel path (`payables.bill.cancel`) and re-entry is the route. Refreshing a registered bill's declared total is a payables change outside 5c.
- GST records from issued documents, GSTR-1/3B export, liability computation and settlement, tax periods and a filing calendar, a liability report screen: 5e (and C6). 5c only makes document tax visible to the existing report and exposes it as a read.
- An AI tax operator run: 5f.
- Reclassifying input tax already posted to payable accounts: forward-only rule; a person may post a reclassification journal.
- A credit note against an invoice whose code was later retired (inactive) still fails as today (`tax_code_inactive`); no bundled revision in this phase retires a code.
- US local rates, nexus, use tax and marketplace rules: C5, outside this roadmap's India-first scope.
- Several GSTINs in one state or across states for one tenant: `tenant_tax_registrations` is unique per (pack, jurisdiction) (`m20260927_000108_tax_registrations.rs:41`); multi-GSTIN is a later registration-model change.
- Mobile override, place-of-supply and tax-date editing: Phase 3 mobile parity.
- Live determination while composing an unsaved invoice: the review step after the draft is saved shows the outcome; a composing-time read can follow.
