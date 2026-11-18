# Tax runtime packs and registrations (roadmap Phase 5a + 5b)

Tax packs are runtime data: each is an extension `COUNTRY_PACK` (one per family
and jurisdiction, id `tax.<family>.<jurisdiction>`), read from the extension
registry once `ACTIVATED`. The six bundled packs are installed per entity as
reviewed, activated seeds by the registry's own gates. Spec:
`.kiro/specs/tax-runtime-packs/`. Endpoints are in `apps/core/src/api/v2/tax.rs`
and follow the v2 wire rules (commands: `POST /api/v2/finance/commands/<op>`
with `{idempotency_key, payload}`; reads: `GET`, returning `{ok, data}`).

## Reads (`tax:read`)

| Read | Parameters | Returns |
|---|---|---|
| `tax/packs` | none | `packs[]` (family, version, label, jurisdictions with code counts), `can_configure` |
| `tax/registrations` | `include_inactive` | `registrations[]` (pack, pinned version, jurisdiction, registration number, `is_active`, `active_code_count`, `update_available`), `can_configure` |
| `tax/resolve` | `registration_id`, `jurisdiction`, `counterparty_country`, `counterparty_region`, `home_region`, `document_date`, `direction`, `item_category`, `party_treatment`, `reverse_charge` | `suggestions[]`: every effective code the determination rules admit, with its reason; unknown facts never remove a candidate |
| `tax/catalog` | `country`, `entity_kind`, `as_of` | engines for the profile editor, now from the entity's active runtime packs |

## Commands (`tax:write` scope and `entity:manage` capability)

| Command | Payload | Effect |
|---|---|---|
| `tax.registration.enable` | `pack_id`, `jurisdiction`, optional `registration_number`, optional `account_map` | Creates or reactivates the registration, creates missing role accounts, creates or refreshes the pack's codes, in one transaction. Conflict if already active. |
| `tax.registration.disable` | `registration_id` | Turns the registration and its codes off. Postings keep their attribution. Re-enable is allowed. |
| `tax.registration.upgrade` | `registration_id` | Re-materializes the codes from the newest active pack version, turns off codes it dropped, records `upgraded_from_version`. |
| `tax.profile.save` | existing payload plus optional `registration_number`, `account_map` | A bundled or runtime plugin also enables its registration atomically; the result carries `registration`. Custom rules create none. |

Each command runs in `uow::execute` (receipt, effect `TAX_REGISTRATION`, audit
row with pack, version, jurisdiction, codes and created accounts) and is
mapped in `finance/commands/authority.rs`. A replayed idempotency key returns
the original receipt.

## Registering a new country's pack

No code change: register a manifest with the existing `extensions.packs.register`
(`policy:manage`), review its config rows with `extensions.config.review`, and
activate it with `extensions.packs.activate`. A tax pack's manifest has one
`REPORTING_MAP` row `tax-pack-meta` (family, display names, registration label,
account roles) and one `TAX_RATE` row per code (payload: `code`, `name`,
`inclusive`, `components`, optional `applies_when`, `order`). `tax::store::export_manifest`
builds one from a descriptor. Registered, reviewed or suspended packs are never
offered to tax; only `ACTIVATED` ones are.

## Running the tests

`apps/core/tests/tax_runtime_packs_db.rs` runs against any Postgres
(`LEDGERMIND_TEST_PG_HOST`, as for `usable_core_db.rs`); the same cases run in the
container suite as `tests-container/tests/tax_runtime_packs.rs`.
