# Party and item data design

Builds on the existing `finance/commercial/master_data/` lane (`parties.rs`, `service.rs`, `catalog.rs`, `types.rs`), the v2 command mapping in `api/v2/domains/commercial.rs`, the suite reads in `api/v2/suite/reads.rs`, and the web `features/contacts` page. Four forward-only tenant-template migrations; nothing in posted history changes.

## Findings that shaped the design

- Attribute row ids are derived from `(party, key, command_id)`, so every update command with the same `address_key` or `channel_key` creates a new row. Editing an address through today's command duplicates it; "email" accumulates one row per save and reads pick the newest. The fix is an optional `address_id` / `channel_id` on the input (update in place) and explicit removal lists on the update spec. Tax identities already key on `(party, jurisdiction, identity_type)`.
- `payment_terms` exists as an entity catalog with an upsert command but nothing links it to a party. A nullable `default_payment_terms_id` is added.
- `parties.status` has a CHECK of `ACTIVE | INACTIVE`. A merged-away party is `INACTIVE` plus an alias row, so the CHECK constraint is never altered.
- The contacts list read is a UNION of `parties` and unclaimed legacy `contacts` rows, and the client fires `commercial.contacts.import` on every load to claim them. After retirement the read is canonical only; claiming stays an explicit command.
- `schema_diff.rs` compares new columns as a superset of the golden fixture but pins the exact list of extra tables, so a new table also edits that list.
- `commercial_lines_v2` already has `catalog_item_id`; E1 is mostly the missing links and the UI.

## Migrations (numbers taken at build time, next free after `main`)

1. `party_terms_link`: `parties.default_payment_terms_id UUID NULL REFERENCES payment_terms(payment_terms_id)`.
2. `party_commercial_fields`: `parties.credit_limit NUMERIC(28,4) CHECK (credit_limit >= 0)`, `default_currency VARCHAR(3)`, `tax_treatment VARCHAR(15) CHECK (... IN ('REGISTERED','UNREGISTERED','COMPOSITION','SEZ','OVERSEAS'))`.
3. `party_merge_and_name_key`: table `party_aliases(alias_party_id PK, target_party_id, merged_command_id, merged_by_kind, merged_by_id, merged_at)` (append-only trigger, `alias <> target`); SQL function `party_name_key(text)` (IMMUTABLE) and `parties.name_key TEXT` backfilled with it and indexed `(entity_id, name_key)`; index on `party_tax_identities (entity_id, identity_value)` and a functional index on lower email channel values.
4. `item_master_links`: `catalog_items.inv_item_id UUID NULL UNIQUE REFERENCES inv_items(item_id)`, `hsn_sac VARCHAR(8)`, `tax_category VARCHAR(31)`.

## Backend

- `master_data/validate.rs` (pure): `normalize_identity_value`, `validate_identity(jurisdiction, type, value)` using `crate::tax::gst::valid_gstin` for GSTIN and structural PAN/other rules, `gstin_state(code)` table, `state_mismatch(gstin, region)`, `Money4` parse for credit limit, `normalize_name` mirror used only for display hints (storage uses the SQL function).
- `parties.rs`: in-place address/channel updates, removal lists, new columns on create/update, `reactivate` through the same update status field, duplicate lookups (`find_duplicates(tx, entity, draft, exclude)`), `merge`.
- Duplicate policy: tax identity match blocks (`DUPLICATE_PARTY`) unless `acknowledge_duplicates`; name and email matches are warnings in the result.
- `commercial.party.merge` (new command): locks source and target in id order, checks versions, writes the alias, closes nothing historic, copies missing attributes to the target, sets source `INACTIVE` with a note, all in one `uow` transaction. Alias resolution is a SQL helper `resolve_party(id)` used by party-scoped reads and by document-create commands; no posted row is updated.
- New reads: `commercial/get_party` extended (commercial fields, `warnings`, `merged_from`, `merged_into`), `commercial/find_party_duplicates`, `commercial/list_contacts` canonical-only; `list_payment_terms` and `list_beneficiaries` already exist.
- Bulk: `commercial.party.import` (batch of create/update rows, per-row idempotency key derived from the batch key and row index) and `commercial.party.bulk_update`; the preview is a read that takes the rows in a request body through the existing POST-read pattern if one exists, else a command-less pure function the client calls on the server's classification endpoint (decided at PR 4 after reading `wire.rs`).
- Catalog: `commercial.catalog.upsert` gains `hsn_sac`, `tax_category`, `track_stock` (creates and links the stock item); `commercial.catalog.link_stock` links an existing stock item.

## Web

- `features/contacts`: list over `search_parties`/`list_contacts`; a party record page (`/customers/:id`, `/vendors/:id`) with sections for details, addresses, tax identities, contacts, terms, roles, bank details; an editor dialog per section built on the shared primitives; duplicate warnings inline; merge flow; CSV import and bulk edit dialogs with a preview table.
- Shared spec (`/Users/jai/.agents/DESIGN.md`) governs: warm neutrals, terracotta accent, Radix/Tailwind primitives from `@finops/ui/primitives`, tabular numerals for money, no colour-only status.
- `packages/api-client`: typed party record, duplicates, import and item calls; query keys stay tenant-scoped.

## Property tests

| # | Property | Where |
|---|---|---|
| P1 | A valid create spec round-trips through `get_party` unchanged (addresses by kind, tax identities, channels, terms, commercial fields) | `tests/party_item_data_db.rs` |
| P2 | Editing an address or channel by id never adds a row; the count of rows per party is unchanged and `row_version` advances | DB |
| P3 | `validate_identity` accepts a GSTIN exactly when `valid_gstin` does, and normalization is idempotent | unit proptest, `master_data::validate` |
| P4 | A generated valid GSTIN yields its state code's state; the mismatch flag is set iff the address region names a different state | unit proptest |
| P5 | Credit limit round-trips exactly as decimal text for any non-negative value with at most four fractional digits; a fifth digit or a negative is rejected | unit proptest plus DB |
| P6 | Duplicate lookup returns a party iff it shares a normalized tax value, normalized name or email; no other party is returned; a party never matches itself | DB |
| P7 | `party_name_key` is idempotent and ignores case, punctuation, spacing and legal suffixes | DB proptest-style cases |
| P8 | Merge: the source's posted documents, lines and open-item events are byte-identical before and after; the alias resolves; the survivor holds the union; replay returns the same receipt | DB |
| P9 | After a merge, party-scoped reads for the survivor include the source's open items, and a second merge of the same source is refused | DB |
| P10 | Clearing email, phone, an address, a tax identity, terms and credit limit removes them from every read; setting them again restores them | DB |
| P11 | Reactivating an inactive party restores `ACTIVE` with the same id and unchanged history; a merged-away party cannot be reactivated | DB |
| P12 | CSV parse then preview is deterministic, previews write nothing (row counts unchanged), and commit equals the previewed create/update set; re-import creates no party | unit proptest (parser/classifier) plus DB |
| P13 | Bulk update applies to every selected party at the expected version and skips (reports) stale ones without failing the batch | DB |
| P14 | A catalog item links to at most one stock item and vice versa; SKU must match; HSN/SAC accepts exactly 4, 6 or 8 digits; a service cannot link | unit proptest plus DB |
| P15 | A line created from a catalog item keeps `catalog_item_id` after issue, and editing the item afterwards changes no issued line | DB |
| P16 | Every new command has a reach decision and every new write requires its scope | `api::v2::reach_coverage` and `api_v2_surface` |

## Out of scope

AI data steward, tax determination on documents (Phase 5c), HSN classification by AI, stock movement (Phase 6), merging of beneficiaries (they stay on the source party).
