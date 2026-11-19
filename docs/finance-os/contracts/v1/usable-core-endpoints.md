# Usable-core endpoints (roadmap Phase 1)

Endpoints added so the web and mobile apps can finish flows the backend already
supported. They live in `apps/core/src/api/v2/suite/` (hand-written; the
generated `ops.rs` and `domains/*` are untouched) and follow the v2 wire rules:
commands are `POST /api/v2/finance/commands/<op>` with `{idempotency_key,
payload}` and a FLAT payload, money and decimals are JSON strings, enum tokens
are UPPER_SNAKE, `x-book-id` is required for book-scoped commands, and a command
can return HTTP 200 with `state` of `DENIED` or `FAILED` (always read `state`).

Tested by `apps/core/tests/usable_core_db.rs` (see "Running the tests").

## Reads

All are `GET /api/v2/finance/reads/<domain>/<name>`, entity-scoped by the
caller's resolved context, returning `{ok, data}`. Lists return
`data: {items, next_cursor}` with a keyset cursor that really advances (pass
`next_cursor` back as `cursor`; `limit` is 1..=200). Money is text.

| Read | Parameters | Capability (any of) |
|---|---|---|
| `commercial/search_parties` | `q`, `role` (CUSTOMER, VENDOR, PAYEE), `status` (ACTIVE default, INACTIVE, ANY), `limit`, `cursor` | `party:read`, `party:write` |
| `commercial/get_party` | `party_id` | same |
| `commercial/find_party_duplicates` | `name`, `email`, `tax_id`, `exclude_party_id` | `party:read`, `party:write` |
| `commercial/preview_party_import` | POST body `{rows}` (up to 500 parsed CSV rows) | `party:read`, `party:write` |
| `commercial/list_beneficiaries` | `party_id`, `status` | same |
| `commercial/list_payment_terms` | none | same |
| `commercial/list_headers` | `kind`, `status` (DRAFT, ISSUED, VOID), `party_id`, `from`, `to`, `q`, `limit`, `cursor` | `party:read`, `invoice:draft`, `bill:draft`, `report:export` |
| `commercial/preview_totals` | `header_id` | same |
| `commercial/list_catalog_items` | `q`, `status`, `item_kind`, `limit`, `cursor` | same |
| `banking/list_accounts` | `status` | `bank:import`, `bank:match`, `report:export`, `audit:read` |
| `banking/get_account` | `bank_account_id` | same |
| `banking/list_staged_rows` | `import_id`, `status`, `limit`, `cursor` | `bank:import`, `bank:match` |
| `expenses/list_claims` | `lifecycle`, `employee_party_id`, `limit`, `cursor` | `party:read`, `bill:draft`, `bill:approve` |
| `inventory/list_items` | `q`, `lifecycle`, `limit`, `cursor` | `party:read`, `report:export`, `invoice:draft`, `bill:draft` |
| `projects/list_projects` | `q`, `lifecycle`, `customer_party_id`, `limit`, `cursor` | `party:read`, `audit:read`, `report:export` (RESTRICTED projects need `audit:read`) |
| `core/search_accounts` | `q`, `account_type`, `active` (default true), `limit`, `cursor` | `party:read`, `journal:post`, `report:export`, `invoice:draft`, `bill:draft`, `bank:import` |

Notes:

* `search_parties` finds employees: `role=PAYEE` (PAYEE-only parties appear in no
  other read). It matches name, external reference and tax-identity value.
* `get_party` returns `addresses` and `channels` newest first, each with its id
  (`address_id`, `channel_id`; tax identities carry `tax_identity_id`), plus
  `default_payment_terms_id` and `default_payment_terms` (`code`, `label`,
  `due_days`). A party update changes an address or channel in place when the
  input names its `address_id` / `channel_id` (the row keeps its id and gains a
  version; an id of another party is `RESOURCE_NOT_FOUND`); an input without an id
  adds a new row. Marking an address primary demotes the other primary address of
  the same kind, and marking a channel primary demotes the other primary channel of
  the same type. `default_payment_terms_id` on create or update must name a
  `payment_terms` row of the entity.
* `get_party` also returns `credit_limit` (four-digit decimal text), `default_currency`,
  `tax_treatment`, `warnings` (`state_mismatch`, `missing_gstin`; never blocking), each
  GSTIN's `state_name`, `pan` and `checksum_valid`, `duplicates` (other live parties
  sharing a tax number, email or normalized name, with `reasons`), `merged_into`
  (set when the party was merged away; it is inactive and read-only) and `merged_from`.
* `find_party_duplicates` is the same lookup for a draft that is not saved yet. A
  normalized name ignores case, punctuation, spacing and legal suffixes (`Pvt Ltd`,
  `Private Limited`, `LLP`, `Inc`, and similar).
* `list_contacts` is canonical only: it reads `parties` and no longer the legacy
  `contacts` table, and it omits parties merged into another. Clients do not run
  `commercial.contacts.import` on load. `list_headers`, AR and AP party filters
  match the surviving party and every id merged into it.
* `list_beneficiaries` never returns the sealed reference or detail hash.
* `list_headers` includes DRAFT documents. A draft's header totals are zero until
  issue, so each row also carries `lines_gross_total`.
* `preview_totals` runs the shared document calculator over a draft's current
  lines (what issue would freeze), with no writes.
* `list_staged_rows` shows what a parse produced before commit (status PARSED,
  MALFORMED, DUPLICATE) so an import can be reviewed.

## Commands

### `commercial.party.update` additions (`party:write`)

`clear_fields` (`credit_limit`, `default_currency`, `tax_treatment`,
`default_payment_terms`), `remove_address_ids`, `remove_channel_ids` and
`remove_tax_identities` (`[{jurisdiction, identity_type}]`) empty or delete the named
data; naming a field that is also set is refused, and an id that is not the party's is
`RESOURCE_NOT_FOUND` for the whole command. Status `ACTIVE` reactivates an inactive
party, except one merged away. Tax numbers are normalized and checked per type;
a refusal is `FORBIDDEN` with reason `invalid_tax_identity:<reason>`. A tax number
already held by another live party is refused as `FORBIDDEN` `duplicate_party:<ids>`
unless `acknowledge_duplicates` is true (also on `commercial.party.create`); similar
names and emails only add `duplicate_name` / `duplicate_email` entries to the result's
`warnings`.

### `commercial.party.import_rows` and `commercial.party.bulk_update` (`party:write`)

`preview_party_import` takes `{rows: [{row, name, roles, email?, phone?, tax_country?,
tax_type?, tax_number?, address_line1?, address_city?, address_region?,
address_postal_code?, address_country?, payment_terms?, credit_limit?,
default_currency?, tax_treatment?, notes?}]}` and answers
`{items: [{row, name, action, party_id, row_version, matched_name, changes, errors,
warnings}], counts}` with `action` one of `create`, `update`, `duplicate`, `invalid`.
It writes nothing. `import_rows` takes the rows a person confirmed, each with
`action` (`create` or `update`) and, for updates, `party_id` and `expected_version`
from the preview, and applies them in one transaction: a failing row (reason
`import_row:<row>:<reason>`) fails the whole command. Blank cells never overwrite
stored values and an import never renames a record. `bulk_update` takes
`{parties: [{party_id, expected_version}], status?, add_roles?, remove_roles?,
default_payment_terms_id?, default_currency?, tax_treatment?}` and returns
`{updated, skipped: [{party_id, reason}]}`; a stale, merged or role-less-after-change
party is skipped and the rest apply.

### Item master: `commercial.catalog.upsert` additions and `commercial.catalog.link_stock` (`party:write`)

`catalog.upsert` takes optional `hsn_sac` (4, 6 or 8 digits) and `tax_category` (a
lowercase slug of at most 31 characters); an absent field leaves the stored value, an
empty string clears it, and a malformed one is `FORBIDDEN` (`invalid_hsn_sac`,
`invalid_tax_category`). `list_catalog_items` returns `hsn_sac`, `tax_category`,
`inv_item_id`, `stock_name` and `prices` (the current BASE-list price per currency, as
exact decimal text); `inventory/list_items` returns the reverse `catalog_item_id`.
`link_stock` is `{catalog_item_id, inv_item_id | null, expected_version}`: it links or
unlinks the stock item an item is tracked as. The stock item must exist in the entity,
carry the same SKU, and not be linked to another catalog item (the database enforces
one catalog item per stock item); a service cannot be linked. Editing an item never
changes a document line: lines keep their own description and price and the id of the
item they were entered from.

### `commercial.party.merge` (`party:write`)

`{source_party_id, target_party_id, expected_source_version, expected_target_version}`.
Records an alias from the source to the target, sets the source inactive and read-only,
and copies to the target whatever it lacks: open roles, contact channels, addresses,
tax numbers (the target's own value wins) and empty commercial fields. Nothing posted
changes. Refused when the ids are equal, a version is stale, either party is already
merged, or the target is inactive. A draft document started on a merged-away id is
created on the survivor.

### `commercial.bank_detail.store` (`party:write`)

Seals a payee's bank details into the workspace vault and returns an opaque
reference for `commercial.beneficiary.register`.

```json
{ "idempotency_key": "...", "payload": {
    "account_number": "1234567890", "routing_code": "HDFC0001234", "account_holder": "Acme" } }
```

Result: `{ "secret_ref": "bds_<32 hex>", "account_display": "****7890" }`.

* Needs `FINANCE_SECRETS_KEY` (32 bytes, base64). Without it the command fails
  with `FEATURE_UNAVAILABLE`; it never stores unsealed data. The capability
  report (`GET /api/v2/finance/capabilities`) says so up front: this operation
  is `available: false` with `unavailable_reason` `vault_not_configured` (no key)
  or `vault_key_invalid` (a key that is not 32 bytes of base64), in both the
  operation row and the inventory row, and the payee dialog shows the reason
  before submit.
* The number is sealed (AES-256-GCM, bound to entity and reference) and stored
  only as ciphertext in `bank_detail_secrets`. The command envelope carries only a
  keyed fingerprint, so the number appears in no receipt, effect or audit row
  (the database test scans every `command*` column for it).
* Same key, same details replays the same reference; same key, different details
  is `IDEMPOTENCY_CONFLICT`.
* No route reveals a stored number. `finance::vault::open` exists for the future
  payment-file writer, which must check its own authority.
* Use the returned values in `commercial.beneficiary.register`
  (`account_display`, `secret_ref`).

### `close.period.request_reopen` (`period:reopen`, needs `x-book-id`)

```json
{ "payload": { "fiscal_period_id": "...", "reason": "...", "request_nonce": 1 } }
```

Opens a pending approval bound to the server-computed digest and returns
`{approval_id, approval_state, deduplicated, expected_version, reason,
expires_at}`. Only a CLOSED period can be requested. Then:

1. A person with `period:reopen` decides it with `workflow.approval.decide`.
   The requester-not-approver rule applies, except that the sole eligible person
   in a one-person workspace may decide their own (the sole-approver waiver).
2. Call `close.period.reopen` with the SAME `fiscal_period_id`, `reason` and
   `expected_version` returned above, plus `approval_id`. Changing the reason or
   letting the period's version move invalidates the approval; request again with
   a higher `request_nonce`. The approval is single-use and lasts 24 hours.

### `close.fiscal_year.open` (`period:close`, needs `x-book-id`)

```json
{ "payload": { "expected_start_date": "2027-01-01" } }
```

Opens the next year: it starts where the latest year ends, runs twelve months and
creates twelve monthly periods named `YYYY-MM` with `seq = year * 12 + month`
(identical to provisioning). A wrong `expected_start_date` fails with
`calendar_moved:<actual start>`; a calendar already more than 24 months ahead of
today fails with `calendar_already_far_ahead`. Nothing is posted.

## Team access (not commands)

Plain authenticated routes under `/api/v2/finance/identity/`, requiring
`entity:manage` (owners) and a human principal. They act only on the caller's own
entity and refuse to grant a scope the caller lacks, any scope outside the owner
scope set, or `SYSTEM_ADMIN`.

| Route | Purpose |
|---|---|
| `GET members` | Active members: `membership_id`, `user_id`, `role`, `granted_scopes`, `version`, `label` (the note on the link they joined through), `is_you` |
| `GET invite-links` | Links with derived `status` (PENDING, ACCEPTED, REVOKED, EXPIRED) and `invitable_roles`; never returns tokens |
| `POST invite-links` | Body `{role, scopes?, note?, ttl_hours?}` (ttl 1..=168, default 72). Returns `{link, token}`; the token is shown once. At most 20 open links |
| `POST invite-links/{id}/revoke` | Revoke an unused link |
| `POST members/{id}/role` | Body `{expected_version, role, scopes?}` |
| `POST members/{id}/end` | Body `{expected_version}` |

The last active owner cannot be demoted or removed. Every change writes a row to
`global_catalog.membership_audit` in the same transaction.

The invitee signs in, then calls the existing `POST /auth/invitations/{token}/accept`
with the link token. A link is single-use, expires, and can be revoked; an existing
member cannot change their own role through one (the link is left unspent), and a
previously removed member is revived in place. Accepting writes both the legacy
assignment and the `entity_memberships` row that finance v2 resolves through.

## Default policy set

Expense submission and preview creation use the policy set named `default`. When
a workspace has never had one, the first such use creates it ACTIVE with default
effect `REQUIRE_APPROVAL` and no rules ("review everything", ADR-0011's starting
posture). A set an owner retires is never recreated. The explicit
`workflow.policy.evaluate` command is unchanged (a missing set is DENY).

## Balance sheet

`reporting/balance_sheet` now includes an equity row "Earnings not yet closed to
equity" (account number empty, revenue minus expense across all revenue and
expense accounts up to the as-at date). Previously revenue and expense accounts
were ignored, so any business with profit or loss got `balanced: false` until a
closing entry existed. No closing journal is required; once profit is closed
into an equity account the row is zero.

## Configuration

* `FINANCE_SECRETS_KEY` — optional; enables the bank-detail vault. Generate with
  `openssl rand -base64 32`. Losing it makes stored details unrecoverable (there
  is no key rotation yet).

## Running the tests

```bash
LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
LEDGERMIND_TEST_PG_PASSWORD=postgres CARGO_INCREMENTAL=0 \
cargo test --manifest-path apps/core/Cargo.toml --test usable_core_db
```

Each test creates and drops its own database (the role needs CREATE DATABASE and
CREATE EXTENSION). With `LEDGERMIND_TEST_PG_HOST` unset they print a notice and
pass.
