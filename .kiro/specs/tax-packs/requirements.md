# Requirements Document

## Current scope — 18 October 2026

The October hard cutover supersedes the historical v1 routes and mutation
tool descriptions in Requirements 1–5 below. The supported setup surface
is the canonical Rust v2 API described in Requirements 6–8. These profiles
are draft calculation configuration; they do not activate registrations,
post journals, calculate income tax or submit returns. Existing bundled
rates are review-required templates, not a claim of current legal coverage.

## Introduction

This document specifies the **Tax Packs** feature — a plugin-style taxation system for LedgerMind that lets a tenant dynamically adopt the tax regime of the jurisdiction it operates in. A *tax pack* is a bundled, versioned JSON descriptor (rates, component splits, chart-account roles, per-jurisdiction code templates) that materializes into ordinary `tax_codes` rows when the tenant *registers* the pack — so every pack computes and posts through the existing audited [`Taxation_Engine`] unchanged. A `TaxProvider` trait supplies the escape hatch for jurisdictions whose rules the descriptor language cannot express.

Two tiers:

- **Tier A — data packs.** Versioned descriptors in `apps/core/src/tax/packs/*.json` compiled into the binary (works offline, incl. the Tauri local runtime). Shipped packs: `in-gst`, `eu-vat`, `uk-vat`, `gcc-vat`, `au-nz-gst`, `us-sales-tax`.
- **Tier B — providers.** The `TaxProvider` trait + registry; `PackProvider` (default `applies_when` matching) and code overrides like `IndiaGstProvider` (intra/inter-state + export selection).

The GraphQL schema stays contract-frozen; all surface is additive REST under `/api/v1/tax/*` plus scope-gated copilot tools.

### Context from prior specs

- **`financial-engines` (complete):** `tax_codes`, `tax_postings`, `compute_tax`, `expand_taxed_entry`, and the `/api/v1/tax/{codes,compute,post,report}` perimeter already exist; `jurisdiction` was previously free-text.
- **`adaptive-accounting-workspace`:** `workspace_preferences.country` (ISO-2) anchors the tenant's home jurisdiction; the seed chart carries `2100 Tax payable` / `1400 Recoverable tax`.
- **Tenant isolation** runs through `db::routing`; new tenant tables join the `tenant_template` fold-in set; `schema_diff.rs` lists fold-in tables exactly.

## Glossary

- **Tax_Pack**: A bundled `PackDescriptor` — `pack_id`, `version`, `display_name`, `account_roles[]`, `jurisdictions[]` (each with `codes[]` templates; `{j}` substitutes the jurisdiction id).
- **Tax_Registration**: A `tenant_tax_registrations` row recording that the tenant enabled (pack_id, jurisdiction), with the filing number, the chosen role→account map, and the materialized `pack_version`.
- **Account_Role**: A semantic slot a pack needs in the chart (e.g. `CGST_PAYABLE`), resolved to an `account_number` at enable time via the registration's `account_map` or the pack's `suggested_number`.
- **Applies_When**: Declarative applicability on a code template (`supply`: domestic|intra_state|inter_state|export, `direction`: OUTPUT|INPUT).
- **Tax_Provider**: The Tier-B trait: `descriptor()`, `classify(jurisdiction, ctx) → Supply`, `resolve(jurisdiction, ctx) → Vec<ResolvedCode>`.

## Requirements

### Requirement 1 — Pack descriptors and materialization

**User Story:** As a product engineer, I want each supported tax system described as versioned data, so that new jurisdictions ship as content, not engine code.

#### Acceptance Criteria

1. THE Tax_Pack catalog SHALL compile every descriptor in `apps/core/src/tax/packs/*.json` into the binary and validate it at registration — rejecting descriptors with unknown account roles, non-decimal or negative rates, malformed `effective_*` dates, or code templates exceeding the `tax_codes.code` VARCHAR(31) bound.
2. WHEN materializing a jurisdiction, THE Tax_Pack machinery SHALL substitute `{j}` into code/name templates, resolve each component's `account_role` through the registration `account_map` (falling back to `suggested_number`), and produce `TaxCodeSpec`s the existing `validate_tax_code` accepts.
3. WHEN a code template declares `effective_from`/`effective_to`, THE materializer and resolver SHALL include it only when the supplied `document_date` falls inside the window (unbounded when the field is absent).

### Requirement 2 — Registrations

**User Story:** As a tenant admin, I want to register my business for the jurisdictions I file in, so that the correct codes and accounts appear without hand-authoring tax codes.

#### Acceptance Criteria

1. WHEN a client calls `POST /api/v1/tax/registrations` with a known `pack_id` and `jurisdiction`, THE Tax_Registration service SHALL upsert each role account through the audited `ACCOUNT_UPSERT` path, insert the registration row, and materialize all of the jurisdiction's code templates as active `tax_codes` stamped with `pack_id`/`pack_version`/`registration_id`.
2. WHEN enabling would collide with an existing `tax_codes.code` row not owned by that registration and not previously materialized by the same pack, THE service SHALL reject with a conflict and roll back the registration.
3. WHEN a client deletes a registration (`DELETE /api/v1/tax/registrations/{id}`), THE service SHALL mark it inactive and deactivate its codes; existing `tax_postings` SHALL keep their attribution.
4. WHEN a registration's `pack_version` differs from the bundled descriptor, `POST /api/v1/tax/registrations/{id}/upgrade` SHALL re-materialize its codes at the current version and deactivate codes the new descriptor no longer ships.
5. `GET /api/v1/tax/registrations` SHALL list registrations with `update_available` when the bundled descriptor is newer.

### Requirement 3 — Provider resolution

**User Story:** As a user (or the copilot), I want the system to tell me which tax code applies to a supply, so that inter-state/export/reverse-charge distinctions don't rely on memory.

#### Acceptance Criteria

1. `GET /api/v1/tax/resolve` SHALL classify the supply from the workspace country (`home_country`), optional `home_region`, and the counterparty's country/region, then return each active registration's applicable materialized codes with a human reason.
2. WHEN the counterparty's country differs from home, THE default classifier SHALL return `export`; same country + equal regions SHALL return `intra_state`; different regions `inter_state`; jurisdiction subdivisions (`US-CA`) SHALL supply `home_region` when the caller omits it.
3. THE `in-gst` pack SHALL be served by a code provider that treats an Indian counterparty without a known state as `unknown` and surfaces BOTH the CGST+SGST and IGST sets rather than guessing.
4. Suggestions SHALL be filtered to codes that exist as active `tax_codes` in the tenant schema (`available` flags the rest).

### Requirement 4 — Provenance and reporting

**User Story:** As an accountant, I want postings attributed to the registration that produced them, so that multi-jurisdiction filings reconcile.

#### Acceptance Criteria

1. WHEN a taxed journal line expands, THE engine SHALL stamp the component metadata with the code's `registration_id` and `jurisdiction`, and the journal projection SHALL persist them on `tax_postings` inside the same transaction.
2. `GET /api/v1/tax/report?registration_id=<uuid>` SHALL filter the report to one registration; omitting it aggregates all postings as before.

### Requirement 5 — Copilot tools

**User Story:** As a copilot user, I want the assistant to list packs, manage registrations, and suggest codes, with the same scope gates as REST.

#### Acceptance Criteria

1. THE tool registry SHALL gain `list_tax_packs`, `list_tax_registrations` (`tax:read`), `enable_tax_pack` (`tax:write`), and `resolve_tax` (`tax:read`), and `tax_report` SHALL accept `registration_id`.
2. All four SHALL dispatch to the registration/provider services directly — registration writes are configuration, not ledger events, so no `command_gate` action is added.

### Requirement 6 — Country and taxpayer profile

**User Story:** As a person or business managing accounts, I want to save my
country, taxpayer kind and reporting period, so that setup and assistance
start from my actual context.

1. THE canonical API SHALL read and append profiles only for its server-resolved
   entity and tenant; taxpayer kind SHALL NOT alter the caller's access role.
2. WHEN saving a profile, THE service SHALL require `tax:write` and the existing
   `entity:manage` capability, a caller-owned idempotency key and the current
   `expected_version`; concurrent stale saves SHALL fail with `VERSION_CONFLICT`.
3. THE service SHALL persist an append-only revision, captured rules, a canonical
   snapshot digest, source references and the command receipt/effect in one
   canonical transaction. Repeating a committed key SHALL recover the original
   receipt, including after the bundled catalog changes.
4. THE profile SHALL accept `PERSONAL`, `SOLE_PROPRIETOR`, `COMPANY`,
   `PARTNERSHIP` or `NONPROFIT`, an explicit two-letter country, and valid ordered
   calendar dates. An incomplete profile without a plugin SHALL remain
   `DRAFT` / `NEEDS_RULES`.

### Requirement 7 — Versioned rule adapters and exact previews

**User Story:** As an accountant or account owner, I want to select versioned
rules and inspect exact draft calculations with their provenance.

1. THE catalog SHALL require country, taxpayer kind and an explicit date;
   unavailable contexts SHALL report `UNSUPPORTED` with a reason. Existing
   transaction-tax packs SHALL NOT advertise personal income-tax support.
2. THE service SHALL pin a bundled plugin's exact version or accept the
   allowlisted `custom-rules@1` adapter with 1–64 structured percentage rules
   and at least one source reference. Custom data SHALL NOT override a bundled
   plugin, execute code or install a runtime module.
3. THE saved snapshot SHALL include every rule intersecting the selected
   period, exact decimal components, jurisdiction and calculator version.
   Duplicate codes, mismatched jurisdictions, invalid dates and invalid
   decimal rates SHALL be rejected.
4. WHEN previewing, THE service SHALL read the requested saved revision,
   validate its digest and calculator version, require an explicit saved code
   and document date inside both profile and rule windows, and call the
   existing exact decimal calculator. A newer profile revision SHALL NOT
   change an earlier revision's result.
5. EVERY preview SHALL identify its profile revision, rule/calculator versions,
   snapshot digest and sources, and return `DRAFT` / `requires_review: true`.
   The surface SHALL report income-tax and filing availability as false.

### Requirement 8 — Grounded advisory Copilot

**User Story:** As a Copilot user, I want help based on my saved tax setup,
without needing to retype it into each conversation.

1. THE shared capability registry SHALL expose `get_tax_profile`,
   `list_profile_tax_engines` and `preview_profile_tax` only with `tax:read`
   and a resolved canonical entity context.
2. THE tools SHALL reuse the same profile/catalog/preview services and return
   revision citations; their closed schemas SHALL reject injected scope,
   arbitrary actions and unknown fields.
3. THE tools SHALL remain read-only and instruct the assistant to explain
   review/unsupported states and ask for missing eligibility facts. They
   SHALL NOT save tax configuration, post transactions or file returns.
