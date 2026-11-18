# Tax runtime packs design

Reuse the extension layer (`apps/core/src/finance/extensions/`) as the pack lifecycle (register, review, activate, suspend, append-only activation log, effective-dated config rows, capability levels). Tax stops owning a pack registry and becomes a reader and materializer. No new tables and no migration are needed: the extension tables already exist in every tenant schema (`tenant_template` revision for X05) and tax registrations/codes already exist (revision 108/109). Nothing in posted history changes.

## Storage mapping (`apps/core/src/tax/store.rs`)

One runtime pack per (family, jurisdiction), because a `COUNTRY_PACK` manifest carries exactly one jurisdiction and its rows must match it.

- Extension pack id: `tax.<family>.<jurisdiction lower-case>` (`tax.in-gst.in`, `tax.us-sales-tax.us-ca`). The family is parsed back from the id and cross-checked against the meta row.
- Manifest: `kind COUNTRY_PACK`, `version` = descriptor version, one capability `tax.calculate.<family>.<jurisdiction>` at level `CALCULATION_SUPPORT` (Phase 5e adds `RETURN_PREPARATION`; `SUBMISSION_ADAPTER` is never declared), bounded resources, provenance source refs, compatibility 1..1.
- Config rows:
  - one `REPORTING_MAP` row `tax-pack-meta` (open-ended) carrying the family, display name, jurisdiction display name, registration label and hint, notes, `approximate`, optional coded `provider`, and the declared `account_roles`;
  - one `TAX_RATE` row per code template: `row_key` is the lower-cased code, the payload holds `code`, `name`, `inclusive`, `components`, `applies_when`. The row window is the template window; an unbounded start is the sentinel `1900-01-01`. The extension convention is an exclusive `effective_to`, tax codes use an inclusive one, so the mapping adds or subtracts one day.
- `assemble(pack_row, config_rows) -> PackDescriptor` rebuilds a single-jurisdiction descriptor, validating with `pack::validate_pack`. `export(descriptor, jurisdiction) -> manifest JSON` is the inverse. P1/P2/P3 prove they agree.
- Families are grouped at read time: `PackCatalog` merges the jurisdictions of every active runtime pack sharing a family and version into one `PackDescriptor`, so the existing `list_packs`, `PackView` and `JurisdictionView` shapes survive.

## Seeding (`store::ensure_bundled`)

A new `pub` function in the extensions module, `install_reviewed_pack_tx`, runs `registry::register_tx`, stamps review on the config rows and runs `activation::activate_tx` for a system principal in one transaction, so the same gates and the same audit trail apply as for a user pack. Reviewer is `system:bundled-tax-pack`, reviewed version = pack version, activation date = the installing day. The activation command id is a UUIDv5 of (entity, pack, version), which makes the append-only log idempotent. Registering a manifest whose hash differs at an existing version reports drift: tax logs it, keeps the stored pack and does not brick the tenant.

Seeding writes, but reads run in `READ ONLY` transactions, so `ensure_bundled(registry, tenant, entity)` is a separate short transaction invoked before a read or write that needs packs. A process-wide set keyed by (tenant, bundled fingerprint) skips the check after the first success. A new bundled version registers and activates, and suspends the prior version for that entity (requirement 1.6); registrations stay pinned and the old rows stay readable by `(pack_id, version)` regardless of state, since a registration's pinned version must remain explainable.

## Entity scope

Extension rows are per `entity_id`; registrations and tax codes are per tenant schema. The v2 handlers have the entity from `ResolvedExecutionContext`. The legacy `TenantContext` callers (Copilot tools) resolve the tenant's first legal entity from `legal_entity_profile` through `store::entity_for_tenant`. The rule is documented in the module: tax registrations are tenant-wide and read the packs of the tenant's primary entity.

## Registry and providers (`provider.rs`)

The `OnceLock<HashMap>` is replaced by a value type `PackCatalog` built from the database (and a `bundled()` constructor used by tests and the offline local runtime before first sync). `provider_for(descriptor)` returns `IndiaGstProvider` when the pack names `in-gst`, else `PackProvider`. Free functions `providers()`, `provider()` and `jurisdictions()` remain, backed by the bundled catalog, for pure unit tests only; production paths take a catalog.

## Determination rules (`pack.rs`, `provider.rs`)

`AppliesWhen` gains `item_category: Option<Vec<String>>`, `not_item_category: Option<Vec<String>>`, `party_treatment: Option<Vec<String>>` and `reverse_charge: Option<bool>`; `ResolveContext` gains `item_category`, `party_treatment` and `reverse_charge` facts. The existing `supply` classification stays the place-of-supply rule (generic classifier, India coded override). Evaluation is "known facts narrow, unknown facts never remove" (requirements 2.2 and 2.3), implemented as one pure function `rule_applies(rule, supply, facts)` that P6 drives with generated contexts. `validate_pack` checks the new vocabulary. Existing bundled JSON stays valid unchanged (all new keys optional).

## Registration service (`registrations.rs`)

The body of enable, disable, upgrade and resolve moves to transaction-level functions (`enable_tx`, `disable_tx`, `upgrade_tx`, `list_registrations_tx`, `resolve_tx`) that take a `&DatabaseTransaction`, the tenant id and the entity id and read packs from the active catalog in the same transaction. The role accounts use the existing tx-level `accounting::insert_chart_account` (so a failed step rolls the accounts back too, tightening today's "separate commits" ordering workaround). The `TenantContext` entry points keep their signatures and wrap the tx functions with `scoped`, so Copilot tools are untouched. Disabling and upgrading behave as today (soft off, retire dropped codes, `upgraded_from_version`); `update_available` becomes "the active version differs from the pinned one".

## One setup path (`tax/profile`)

`catalog` and `snapshot` become tx-aware (`catalog_tx`, `snapshot_tx`) and read the active catalog, so a new country's pack is selectable. The save handler, after inserting the revision and before the receipt, calls `registrations::ensure_enabled_tx` for non-custom plugins. `SaveTaxProfile` gains optional `registration_number` and `account_map`, skipped when absent so existing idempotency digests do not change. `enable_tx` is idempotent: active at the same version is a no-op; disabled is reactivated; active at an older version is left to `upgrade`. The profile outcome returns `registration` beside `profile`.

## v2 surface (`api/v2/tax.rs`)

Commands `tax.registration.enable`, `tax.registration.disable`, `tax.registration.upgrade` through `wire::command` and `uow::execute` (receipt, effect `TAX_REGISTRATION`, audit detail with pack, version, jurisdiction, code list). Reads `tax/registrations` and `tax/packs`. Added to `OPS` and `READS`, which `api/v2/meta.rs` already chains into the capabilities inventory, so `ops.rs` is not edited. Gates: writes `tax:write` + `entity:manage` (`can_configure`), reads `tax:read`. Registering and activating a pack stays on the existing `extensions.*` commands (`policy:manage`); the Taxes page links to the installed packs inspector for that.

## Web (`apps/web/src/features/tax/`)

`TaxPage` derives `country` from the saved profile query, falling back to workspace preferences, and renders tabs from a pure `taxTabs(country, loading)`: GST only for `IN`, and while the country is unresolved only the setup tab renders. `TaxSetupPanel` gets a `RegistrationsSection`: list with status badge, version, "Update available", Enable/Disable/Upgrade with a confirmation dialog stating accounts and codes, error text in words, and a success line after save ("Registration enabled, N codes created"). Radix primitives and tokens only; screenshots at 375px and 1280px, light and dark.

## Testing

- Pure unit and proptest: P1 to P3 and P6 in `tax/store.rs` and `tax/provider.rs`; validation vocabulary in `tax/pack.rs`.
- Container (`tests-container/tests/tax_runtime_packs.rs`, `#[path]`-includes nothing new beyond what `finance_extensions.rs` already shims): P4, P5, P7 (the acceptance test), P8, P9, P10, plus the uow receipt and audit rows for each registration command.
- `usable_core_db.rs`-style test against a private Postgres for the SQL the sandbox can run (the Docker suite cannot run in the Claude sandbox).
- Web: component tests for every state of the registrations section and P11.
- Regression: golden parity, `schema_diff.rs`, the capabilities inventory counts and the existing tax and extension tests.

## Rejected alternatives

- A new `tax_pack_catalog` table: duplicates the registry's review and activation lifecycle.
- Seeding by SQL migration only: cannot reach tenants provisioned after the migration, and cannot follow new bundled versions.
- Keeping `OnceLock` and merging DB packs into it: process-wide state cannot be tenant-scoped.
- One extension pack per family with many jurisdictions: the manifest schema allows exactly one jurisdiction.
