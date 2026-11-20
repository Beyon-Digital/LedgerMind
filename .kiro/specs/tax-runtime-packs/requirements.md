# Tax runtime packs and one setup path (roadmap Phase 5a + 5b)

Scope: gaps C1 (packs are compiled in), C2 (two disconnected halves) and C6 (India-only UI shown everywhere) from [the roadmap](../../../docs/roadmap/2026-11-ai-run-suite.md). Continues [tax-packs](../tax-packs/requirements.md), whose compiled registry this replaces. Automatic determination on documents (C3), HSN/SAC, TDS and returns from the books (C4/C5) are later phases and are out of scope here; this phase only makes determination rules pack *data* and the resolver able to evaluate them.

Constraints that bind every requirement: exact `Decimal` money; audit before forwarding (every write goes through `uow::execute`); tenant isolation through `db::routing`; prepare-and-export only (no filing partner, no authority submission); the golden parity suite and `schema_diff.rs` stay green; no edit to posted history; no legacy financial `/api/v1` route is added; `apps/core/src/finance/copilot/**` and `apps/core/src/api/v2/ops.rs` are untouched.

## Glossary

- **Runtime pack**: a `COUNTRY_PACK` row set in the extension registry (`extension_packs`, `extension_pack_config_rows`, `extension_activations`) that describes one jurisdiction of a tax system. Its identifier is `tax.<pack_id>.<jurisdiction>` in lower case (`tax.eu-vat.de`).
- **Pack family**: the `pack_id` users and registrations see (`eu-vat`, `in-gst`, `sg-gst`). A family is the set of activated runtime packs sharing it.
- **Bundled seed**: one of the six JSON descriptors under `apps/core/src/tax/packs/`, installed into the registry as reviewed, activated runtime packs.
- **Active pack**: a runtime pack in state `ACTIVATED`, compatible with the running contract. Only active packs are read by tax.
- **Determination rule**: the `applies_when` block of a code template: `supply`, `direction`, `item_category`, `not_item_category`, `party_treatment`, `reverse_charge`.

## 1. Runtime registry (C1)

1.1 WHEN tax needs a pack (catalog, enable, upgrade, resolve, profile save) THEN it SHALL read it from the extension registry of the caller's legal entity, and SHALL consider only active packs. A pack that is `REGISTERED` or `SUSPENDED`, or whose compatibility range excludes the running contract, SHALL NOT be offered or enabled.

1.2 WHEN the registry is read for an entity that lacks a bundled seed (or lacks the seed's current version) THEN the seed SHALL be installed first through the same registration, review and activation gates a user pack passes, recorded with a system reviewer and the bundled version. Installing SHALL be idempotent: a second run SHALL change no row and append no activation event.

1.3 WHEN a runtime pack is registered THEN `PackDescriptor` data SHALL round-trip through the stored rows: a code template's code, name, inclusive flag, components (name, rate string, account role, compound), determination rule and effective window SHALL survive unchanged, including open-ended windows. Rates SHALL stay decimal strings and never pass through a binary float.

1.4 WHEN a pack is registered without any code change to the binary (a new country's VAT, for example) THEN, after review and activation by a holder of `policy:manage`, it SHALL appear in the pack catalog, SHALL be enabled as a registration, and its codes SHALL calculate through the audited engine exactly as a bundled pack's do.

1.5 WHEN a pack's rows are invalid for tax use (a role referenced but undeclared, a rate that is not a non-negative in-domain decimal, a code longer than 31 characters or duplicated within a jurisdiction, an inverted window) THEN assembling it SHALL fail with a named reason and SHALL NOT make the pack available. Registration of such a pack through the extension commands remains allowed (it stays unavailable to tax until fixed by a new version).

1.6 WHEN a bundled descriptor gains a new version THEN installing it SHALL register and activate the new version and suspend the previous one for that entity, and existing registrations SHALL stay pinned to the version they were materialized from until upgraded. The old version's rows SHALL remain readable (append-only history).

1.7 The `TaxProvider` trait and the India provider SHALL remain: a pack whose manifest names a coded provider SHALL be served by that provider; every other pack SHALL be served by the data-driven provider. A pack naming a provider the binary lacks SHALL fall back to the data-driven provider and say so in its readiness reason.

## 2. Determination rules as data (C1, feeding C3)

2.1 A code template's `applies_when` MAY constrain `supply`, `direction`, `item_category`, `not_item_category`, `party_treatment` and `reverse_charge`. Values SHALL be validated at pack assembly: supply in {domestic, intra_state, inter_state, export}, direction in {OUTPUT, INPUT}, party treatment in {registered, unregistered, composition, sez, overseas}, categories lowercase slugs.

2.2 WHEN the resolver evaluates a template THEN a rule key SHALL constrain the result only when the caller supplied the corresponding fact. An unknown fact SHALL never remove a template; a known fact that fails a rule SHALL remove it. Therefore adding a known fact to a context SHALL never add a template to the result.

2.3 WHEN `item_category` is known and a template lists it in `not_item_category`, or lists `item_category` that excludes it, THEN the template SHALL NOT apply. A `reverse_charge: true` template SHALL be removed only when the caller states reverse charge does not apply, and a `reverse_charge: false` template only when the caller states it does; an unknown reverse-charge fact SHALL remove neither.

2.4 Resolution SHALL keep returning every effective template that passes the rules (a candidate list for a person or the copilot to choose from), never a silent single pick; automatic selection on documents is Phase 5c.

*Fulfilled 20 November 2026 by [india-tax-determination](../india-tax-determination/requirements.md) (Phase 5c, slices 4a to 9). `resolve` still returns the candidate list. The document kernel's determination, not the resolver, picks a code, and only when exactly one candidate remains under a registration whose pack declares rate selection (`in-gst 2026.2.0`); any other line is `UNRESOLVED` and a person chooses among the candidates. Proof: `documents::determine::tests` (Properties 7 to 10), `tests/tax_determination_db.rs` and the container `tax_determination` suite, and the browser run in `docs/qa/india-tax-determination-e2e/`.*

## 3. One setup path (C2)

3.1 WHEN a tax profile is saved with a bundled or runtime plugin THEN, in the same transaction as the profile revision, the matching registration SHALL be enabled (created, or re-activated, or left as is when already active at the same version), its role accounts SHALL be created only where missing, and its codes SHALL be created or refreshed as active `tax_codes` stamped with pack, version and registration. If any step fails, no part (revision, registration, accounts, codes, receipt) SHALL persist.

3.2 WHEN the same save is replayed with the same idempotency key THEN the original receipt SHALL be returned and nothing SHALL change. WHEN the profile is saved again for the same plugin THEN no duplicate registration or code SHALL be created and the registration number SHALL change only if one is supplied.

3.3 WHEN a profile names `custom-rules` THEN no registration SHALL be created; its codes remain a captured draft calculation as today.

3.4 `tax.registration.enable`, `tax.registration.disable` and `tax.registration.upgrade` SHALL be canonical v2 commands (in `api/v2/tax.rs`, listed in the capabilities inventory), each requiring `tax:write` and `entity:manage`, a caller-owned idempotency key, and the uow receipt, effect and audit. A read SHALL list registrations (with `update_available`, readiness and code counts) and the pack catalog for the entity, requiring `tax:read`.

3.5 WHEN a registration is disabled THEN its registration and codes SHALL be deactivated, while existing `tax_postings` and journal tax snapshots keep their attribution. A disabled registration SHALL be re-enableable. Chart accounts SHALL NOT be deleted or deactivated.

3.6 WHEN a newer active version of a registration's pack exists THEN the registration SHALL report `update_available` and `upgrade` SHALL re-materialize its codes at the newer version, retire codes the new version no longer ships, provision accounts for roles it newly introduces, and record the previous version.

3.7 The existing Copilot tools (`list_tax_packs`, `list_tax_registrations`, `enable_tax_pack`, `resolve_tax`) SHALL keep their shapes and scope gates and SHALL read the runtime registry.

## 4. Web (C6)

4.1 The Taxes page SHALL show the "Prepare GST" tab only when the workspace's country is India. For any other country the first tab SHALL be the tax setup. The decision SHALL come from the saved tax profile's country, else the workspace preference country, and SHALL NOT flash the GST tab while that is loading.

4.2 The setup panel SHALL show the entity's registrations with status, the pack version, `update available`, and the buttons Enable (from the catalog), Disable and Upgrade, each confirming what it changes, naming the accounts and codes involved, and showing every failure in words. Saving a profile SHALL state that it enabled the registration.

4.3 The UI SHALL follow the shared design specification (`/Users/jai/.agents/DESIGN.md`): Radix-based primitives, token-only styling, status never by colour alone, tabular numerals for rates, and shall pass the 375px/1280px light and dark review.

## Properties (one property test each)

- **P1** Round trip: for every valid descriptor and jurisdiction, assembling the exported rows yields the same templates (code, name, inclusive, components, rules, window). (1.3)
- **P2** Exported manifests validate: every exported manifest passes the closed-schema `parse_manifest`, owns no schema, and its config rows satisfy the registry's own constraints. (1.3, 1.5)
- **P3** Bundled parity: for every bundled pack, jurisdiction and document date, materializing the assembled runtime pack is identical to materializing the compiled descriptor. (1.3)
- **P4** Seed idempotence: installing seeds twice leaves rows and activation events unchanged. (1.2)
- **P5** Only active packs are readable by tax; registered, suspended and incompatible packs are not. (1.1)
- **P6** Known facts only narrow: for any context and added fact, the resolved set shrinks or stays; an unknown fact never removes a template. (2.2, 2.3)
- **P7** New country with no code change: register, review, activate a new VAT pack, enable it, resolve a code and calculate exact tax. (1.4)
- **P8** Profile save is atomic and replay-safe: a failing enable rolls back the revision; a replay creates nothing; a re-save adds no duplicate registration or code. (3.1, 3.2)
- **P9** Disable keeps history and is reversible; upgrade retires dropped codes and records the previous version. (3.5, 3.6)
- **P10** Tenant isolation: a pack registered in one tenant is not visible or enableable in another. (1.1)
- **P11** India-only tab: the GST tab renders for IN and for no other country, including while loading. (4.1)
