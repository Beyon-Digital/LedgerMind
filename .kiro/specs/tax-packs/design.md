# Design — Tax Packs (plugin taxation)

## Canonical draft profiles — 18 October 2026

The v1 design below is historical. The new setup flow uses the existing Rust
finance authorization and command unit of work, with a small adapter over
the existing exact decimal tax calculator. No second accounting engine or
legacy financial route is introduced.

| Boundary | Contract |
|---|---|
| Catalog | `GET /api/v2/finance/reads/tax/catalog?country=GB&entity_kind=COMPANY&as_of=2026-10-18` |
| Saved profile | `GET /api/v2/finance/reads/tax/profile`, optional `version` |
| Exact preview | `GET /api/v2/finance/reads/tax/preview?profile_version=1&code=EXAMPLE&amount=100.0000&document_date=2026-10-18`, optional `mode` |
| Append draft | `POST /api/v2/finance/commands/tax.profile.save`, canonical `{idempotency_key,payload}` |
| Client | `packages/api-client/src/tax-v2.ts`; wrapped reads and same-key command recovery |
| Copilot | Read-only profile, catalog and revision-pinned preview in the canonical shared tool registry |

Reads use the normal `{ok:true,data:...}` envelope. Profile reads return
`data.profile`, which is null before setup; commands return the standard
receipt/effects. Catalog `can_configure` reflects `tax:write` plus
`entity:manage`. A taxpayer kind is an accounting context, never an
authorization role.

`tax/profile/catalog.rs` validates country, jurisdiction, dates and the
allowlisted plugin/version, then captures validated tax-code definitions.
Bundled descriptor provenance is labeled `bundled:...`; it does not pretend
to be an official legal source. User-provided source references remain
unverified references for review. `custom-rules@1` is structured percentage
data, not executable plugin code or a statutory income-tax engine.

Tenant migration `m20261018_000154_create_tax_profile_revisions` stores the
snapshot at `(entity_id,version)`, its SHA-256 digest, creator and command ID.
SQL triggers reject update, delete and truncate; the migration is forward
only. The command locks the entity profile anchor before checking the latest
revision, appends the new revision and writes its receipt/effect/audit in the
same canonical transaction. Replay precedes catalog resolution, so existing
receipts survive later bundle upgrades.

Preview reads a specific immutable revision in a repeatable read-only tenant
transaction, verifies its digest and calculator version, checks profile and
rule date windows, and delegates to `compute_tax_str`. Exact money remains
four-decimal strings end to end. The UI and Copilot can review a draft
calculation without activating a registration or writing financial rows.

Existing tax resolution also now rejects stale provider versions until a
reviewed registration upgrade, and checks registration ownership before
marking resolved codes available. Tax posting snapshots retain rate, price
treatment, document date, rule provenance and calculator version.

## Architecture

```
bundled JSON descriptors ──► PackDescriptor (parse+validate, once)
        │ pack_id
        ▼
provider registry ── TaxProvider ─┬─ PackProvider   (declarative applies_when)
   (OnceLock static)              └─ IndiaGstProvider … (code overrides)
        │
        ▼
tenant_tax_registrations ──► materialize() ──► tax_codes (+pack provenance)
        │                                          │
        └──── resolve() ◄──── supply classify      ▼
                     suggestions          tax_postings (+registration_id, jurisdiction)
```

Key decision: **packs produce ordinary `tax_codes`** — the engine
(`compute_tax`, `expand_taxed_entry`, the `tax_postings` projection, the
report) is untouched except for the two provenance columns. No WASM, no
runtime plugin loading: descriptors are `include_str!`'d so the Tauri local
runtime gets identical behavior offline.

## Files

| File | Change |
|---|---|
| `src/tax/pack.rs` + `src/tax/packs/*.json` | Descriptor types, `validate_pack`, `materialize`, `builtin_packs`, `into_code_with_provenance` |
| `src/tax/provider.rs` | `Supply`, `ResolveContext`, `ResolvedCode`, `TaxProvider`, `PackProvider`, `IndiaGstProvider`, registry (`OnceLock`), `jurisdictions()` |
| `src/tax/registrations.rs` | `PackView`/`TaxRegistration`/`EnableRequest`/`ResolveRequest`, `list_packs`, `list_registrations`, `enable/disable/upgrade_registration`, `resolve_tax` |
| `src/tax/types.rs` | `TaxCode` gains `pack_id`/`pack_version`/`registration_id` (Option, `skip_serializing_if`) |
| `src/tax/service.rs` | `TAX_CODE_SELECT` + `row_to_tax_code` carry provenance; `expand_taxed_entry` stamps `jurisdiction`/`registration_id` into line `tax` meta; `tax_report` gains `registration_id` filter; `scoped`/`db_err`/`TaxError::validation` → `pub(crate)`/`pub` |
| `src/ledger/projections.rs` | `tax_postings` insert reads `registration_id`/`jurisdiction` from meta |
| `migrations/tenant_template/m20260927_000108_tax_registrations.rs` | new table + provenance columns + indexes |
| `src/api/mod.rs` | `GET /tax/packs`, `GET\|POST\|DELETE /tax/registrations`, `POST /registrations/{id}/upgrade`, `GET /tax/resolve`; report gains `registration_id` query |
| `src/copilot/tools.rs` | `list_tax_packs`, `list_tax_registrations`, `enable_tax_pack`, `resolve_tax`; `tax_report` accepts `registration_id` |
| `tests-container/tests/schema_diff.rs` | `extra_tables` += `tenant_tax_registrations` |

## Pack descriptor schema

```json
{
  "pack_id": "in-gst", "version": "2026.1.0", "display_name": "…",
  "provider": "in-gst"?,                       // Tier-B override id
  "registration_label": "GSTIN",
  "account_roles": [{"role": "CGST_PAYABLE", "suggested_number": "2110",
                     "suggested_name": "CGST payable", "account_type": "LIABILITY"}],
  "jurisdictions": [{"id": "IN", "name": "India", "codes": [{
      "code": "GST{rate}", "name": "…", "inclusive": false,
      "effective_from": "YYYY-MM-DD"?, "effective_to": "YYYY-MM-DD"?,
      "applies_when": {"supply": "intra_state", "direction": "OUTPUT"?}?,
      "components": [{"name": "CGST", "rate": "9", "account_role": "CGST_PAYABLE"}]
  }]}]
}
```

## Supply classification (default)

`counterparty_country != home_country` → `export`; same country, equal regions
→ `intra_state`, differing → `inter_state`; otherwise `domestic`. A `XX-YY`
jurisdiction id supplies `home_region = YY` when absent (US packs). `applies_when.supply`
`domestic` also matches `intra_state` and `unknown` (a domestic code is never
wrong on an under-specified supply); `unknown` additionally surfaces both
`intra_state` and `inter_state` sets (that's how IN GST behaves when the
counterparty state is missing).

`IndiaGstProvider::classify` overrides: any non-IN counterparty ⇒ `export`
(LUT); IN counterparty without a known region ⇒ `unknown` (never guess).

## Registration lifecycle

- **Enable** (`POST /tax/registrations`): validate pack + jurisdiction +
  account_map keys ⊆ declared roles → `upsert_account` per role (audited
  `ACCOUNT_UPSERT` events — the single ledger path; chart writes never bypass
  it) → one tenant txn: insert-or-reenable the registration row, then for each
  materialized spec INSERT, or UPDATE when the existing row is owned by this
  registration or pack — else `Conflict` and the whole txn rolls back.
- **Disable**: registration `is_active=false` + all owned codes deactivated.
- **Upgrade**: re-materialize at the bundled `version`; codes the new
  descriptor dropped are deactivated (postings keep the dead code's history).
- `update_available` on the list view flags `pack_version != bundled.version`.

## Provenance on postings

`expand_taxed_entry` puts `jurisdiction` (always) and `registration_id` (when
the code is pack-owned) into the line `tax` meta; `apply_journal_entry`
persists them. Hand-authored codes write `NULL`/'' — reports unchanged for
them.

## Scope model

Reads `tax:read`; writes `tax:write`. Registration writes are tenant
configuration (like `create_tax_code`), so they do not enter `command_gate`'s
`ACTION_SCOPES`.

## Shipped packs

| pack | jurisdictions | notes |
|---|---|---|
| `in-gst` | IN | CGST+SGST / IGST slabs incl. GST-2.0 effective windows (28% sunset, 40% demerit), `EXP0` |
| `eu-vat` | 27 member states | STD/RED/RED2/ZERO domestic + `-RC` export reverse-charge |
| `uk-vat` | GB | 20/5/0 + `EXP` |
| `gcc-vat` | AE, SA, BH, OM | incl. legacy-rate windows (SA 5%, BH 5%) |
| `au-nz-gst` | AU, NZ | 10/15 + FREE/ZERO + EXP |
| `us-sales-tax` | 51 (`US-XX`) | statewide base only, `approximate: true`, `NR` interstate no-nexus code |

## Deferred (out of scope)

Runtime-loaded/WASM plugins, hosted catalog sync, place-of-supply services
beyond region codes (EU OSS distance-selling thresholds), US local surtaxes,
Settings UI surface.
