# Party and item data (roadmap Phase 4)

Scope: gaps D1 to D6 and E1 from [the roadmap](../../../docs/roadmap/2026-11-ai-run-suite.md). The AI data steward (last bullet of roadmap Phase 4) waits for Phase 2 and is out of scope. Continues [usable-core](../usable-core/requirements.md), whose `EntityPicker` and v2 read/command surface it builds on.

Constraints that bind every requirement: exact `Decimal` money; audit before forwarding (every write goes through `uow::execute`); tenant isolation through `db::routing`; no edit to a posted document, journal or snapshot; the golden parity suite and `tests-container/tests/schema_diff.rs` stay green (new tables and columns only as new tenant-template migrations; new tables are added to the schema_diff extra-table list); no financial `/api/v1` route is added; `apps/core/src/tax/**` is untouched except for calling `valid_gstin`; `apps/core/src/finance/copilot/**` is untouched; every mounted command has exactly one reach decision (party writes are `Always`: a person is required).

## Glossary

- **Party**: one `parties` row, a real counterparty. It holds one or more open roles (`CUSTOMER`, `VENDOR`, `PAYEE`).
- **Party record**: the party plus its addresses (by kind), tax identities, contact channels, payment terms, roles, bank details (beneficiaries) and the commercial fields added here.
- **Tax treatment**: how a counterparty is registered for tax: `REGISTERED`, `UNREGISTERED`, `COMPOSITION`, `SEZ`, `OVERSEAS`. It is the party fact that Phase 5c determination reads; this phase only stores it.
- **Alias**: an append-only row recording that a merged-away party id now resolves to a surviving party id.
- **Duplicate candidate**: another party in the same entity that shares a tax identity value, a normalized name, or a contact email with the party being created or changed.
- **Item master**: one `catalog_items` row, optionally linked to one stock `inv_items` row, carrying HSN/SAC and a tax category.

## 1. Full party record (D1)

1.1 WHEN a person opens a customer or vendor THEN the app SHALL show its addresses grouped by kind (registered, billing, shipping, remit-to, other), tax identities, contact channels, default payment terms, open roles and bank details, and SHALL let a holder of `party:write` add and change each of them.

1.2 WHEN an existing address is edited THEN the system SHALL update that address in place (same `address_id`, `row_version` advanced) and SHALL NOT create a second row for the same logical address. The same SHALL hold for a contact channel edited by id.

1.3 WHEN the party list or a party record is read THEN it SHALL come from the canonical `parties` model only (see 5.6), and SHALL show email, phone, primary tax identity, roles, status and the commercial fields.

1.4 WHEN a payment term is chosen for a party THEN the party SHALL reference an existing `payment_terms` row of the same entity, and a term that does not exist SHALL be rejected. Payment terms SHALL be creatable and listable from the same screen.

1.5 WHEN a role is added or removed THEN a role SHALL be opened or closed append-only (a closed role is history), and a party SHALL never be left with no open role by an update.

1.6 WHEN the record is shown on a 375px screen THEN every section SHALL stay usable without horizontal page scroll, and status SHALL never be conveyed by colour alone.

## 2. Commercial fields and validation (D2, D3)

2.1 A party SHALL optionally carry a credit limit (exact decimal, non-negative, at most four fractional digits), a default currency (three uppercase letters) and a tax treatment from the closed set above. Credit limit SHALL travel as decimal text, never as a JSON number or binary float.

2.2 WHEN a tax identity is saved THEN its value SHALL be normalized (trimmed, upper-cased, inner spaces removed) and validated for its type: GSTIN by `valid_gstin` (length, state code, PAN structure, checksum), PAN by structure, and other types by length and character set. An invalid value SHALL be rejected with a named reason and SHALL NOT be stored.

2.3 WHEN a GSTIN is valid THEN the system SHALL derive its state (two-digit code to state name) and PAN (characters 3 to 12). WHEN a party also has an address whose region names a different state THEN the record SHALL flag a state mismatch. The flag SHALL be a warning shown to a person, not a rejection.

2.4 WHEN a tax treatment of `REGISTERED` or `COMPOSITION` is set for an Indian party THEN the system SHALL warn (not reject) when no valid GSTIN is on record. A party that is `UNREGISTERED` or `OVERSEAS` SHALL NOT be required to have one.

## 3. Duplicate detection and merge (D4)

3.1 WHEN a party is created or updated THEN the system SHALL look for duplicate candidates by tax identity value (normalized), by normalized name (case, punctuation, spacing and common legal suffixes such as "Pvt Ltd", "Private Limited", "LLP", "Inc" ignored) and by contact email (case-insensitive), within the same entity, excluding the party itself and merged-away parties.

3.2 WHEN a create or update would give a party a tax identity value already held by another live party THEN the command SHALL be refused (`FORBIDDEN`, reason `duplicate_party:<ids>`, because the error vocabulary is a locked set of 17 codes) naming the candidates, unless the request states `acknowledge_duplicates`. Name and email matches SHALL never block and SHALL be returned as warnings in the command result.

3.3 A read SHALL return the duplicate candidates for a draft (name, email, tax ID) so the form can warn before saving, and for an existing party so a person can start a merge.

3.4 WHEN two parties are merged THEN the system SHALL: record an alias from the source to the target; set the source inactive; union the source's open roles, channels, addresses and tax identities into the target without overwriting any target value; keep the source row, its beneficiaries and all its history; and SHALL NOT update any posted document, journal line, open-item event or snapshot. Merging a party into itself, into an inactive party, or into a party that is itself an alias SHALL be refused.

3.5 WHEN a party id that has been merged away is given to a party-scoped read or to a create-document command THEN it SHALL resolve to the surviving party through the alias, so open items, statements and aging for the survivor include the source's items without any item row being edited.

3.6 Merging SHALL be idempotent per idempotency key, and a replay SHALL return the original receipt. A merge SHALL be recorded in the audit trail before it is applied.

3.7 WHEN a party is inactive THEN a person SHALL be able to reactivate it (status back to `ACTIVE`, same id, history intact), except a party that has been merged away.

3.8 WHEN an optional field (email, phone, address, tax identity, default terms, credit limit, default currency, tax treatment, notes) is cleared THEN the stored value SHALL actually be removed or nulled, and reading it back SHALL show it empty. Removal of a contact channel, address or tax identity SHALL be by id or key through the update command and SHALL advance the party `row_version`.

3.9 WHEN the contacts list is loaded THEN the app SHALL NOT issue `commercial.contacts.import`. The legacy `contacts` table SHALL no longer be read by the list or any party read; its claim into `parties` remains available as an explicit command for old tenants only.

## 4. Bulk import and edit (D6)

4.1 WHEN a person uploads a CSV of parties THEN the app SHALL parse it, show a preview that classifies every row as `create`, `update` (matched by tax identity or by name key), `duplicate` (needs a decision) or `invalid` (with the reason), and SHALL write nothing until the person confirms.

4.2 WHEN the person confirms THEN the commit SHALL apply exactly the rows the preview classified as create or update (minus any the person excluded) in one command per batch, atomically, with per-row idempotency so re-importing the same file creates no new party.

4.3 WHEN the same file is previewed twice THEN both previews SHALL be identical; WHEN it is previewed after a commit THEN every committed row SHALL classify as `update` with no change.

4.4 WHEN several parties are selected THEN a person SHALL be able to apply one patch (status, role, default terms, default currency, tax treatment) to all of them with a preview of the count, committed atomically; a party whose `expected_version` moved SHALL be reported and skipped without failing the rest.

4.5 Money and dates in a CSV SHALL be parsed as exact decimal text and ISO dates; a malformed value SHALL make that row `invalid`, never coerced.

## 5. One item master (E1)

5.1 A catalog item SHALL carry an HSN/SAC code (4, 6 or 8 digits) and a tax category (a lowercase slug matching the determination vocabulary of the tax packs). Both are optional and validated when present.

5.2 A catalog item MAY be linked to exactly one stock item (`inv_items`), and a stock item SHALL be linked to at most one catalog item. WHEN linked, the stock item's SKU SHALL equal the catalog SKU, and the link SHALL be refused otherwise.

5.3 A person SHALL be able to link a catalog item of kind `GOOD` to an existing stock item from the item screen, and to unlink it. A `SERVICE` SHALL never be linked to stock. Creating the stock item itself (warehouses, accounts, opening stock) belongs to the inventory screens of roadmap Phase 6, so the link command takes an existing stock item and does not create one.

5.4 WHEN an invoice or bill line is entered THEN a person SHALL be able to pick a catalog item through the searchable picker, which SHALL fill description, unit of measure, default price (for the document currency, where one exists), HSN/SAC and tax category. The line SHALL keep `catalog_item_id`, and issued documents SHALL keep it unchanged.

5.5 An item change SHALL never rewrite a posted or draft line: a document line keeps the description, quantity, price and item reference it was entered with. The HSN/SAC and tax category in force when a document is issued are stamped on its tax rows by the tax determination of roadmap Phase 5c, which reads them from the item.

*Fulfilled 20 November 2026 by [india-tax-determination](../india-tax-determination/requirements.md) (Phase 5c, slices 1 and 5). Determination reads the item's HSN/SAC and tax category on every draft path and again at issue, and each issued `commercial_line_taxes` row carries them with the code, pack, registration and source. A later item edit changes only the next determination: a saved line is never rewritten, and issue refuses a draft whose determination changed until a person reviews it. Proof: `p1_stamp_fidelity` and `p12_issue_recheck_is_fail_closed_leaves_nothing_and_converges` in `tests/tax_determination_db.rs`, and in `docs/qa/india-tax-determination-e2e/` the rows of an invoice for item `CONSULT-18` (SAC 998314, `gst-18`).*

## 6. Authorization and audit

6.1 Every new command SHALL require `party:write` (items: the existing catalog write scope), SHALL pass through `uow::execute` so its receipt and audit event exist before any effect is visible, and SHALL have exactly one reach decision, `Always` for party and item writes.

6.2 Every new read SHALL require `party:read` (or the catalog read scope), resolve the entity from the caller's binding, return money as text and never return a secret reference.
