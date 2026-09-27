# Implementation Plan — Tax Packs

## Tasks

- [x] 1. Pack descriptors — `src/tax/packs/*.json` ×6 (in-gst, eu-vat, uk-vat, gcc-vat, au-nz-gst, us-sales-tax)
  - `PackDescriptor`/`CodeTemplate`/`ComponentTemplate`/`AppliesWhen`/`AccountRole` types, `validate_pack`, `materialize` (`{j}` substitution, account_map, effective windows), `builtin_packs` (`include_str!`), `into_code_with_provenance`.
  - _Requirements: 1.1, 1.2, 1.3_
- [x] 2. Provider trait + registry — `src/tax/provider.rs`
  - `Supply`, `ResolveContext`, `ResolvedCode`, `TaxProvider` (default classify + `applies_when` resolve), `PackProvider`, `IndiaGstProvider`, `OnceLock` registry, `providers()`/`provider()`/`jurisdictions()`.
  - _Requirements: 3.1–3.4_
- [x] 3. Migration `m20260927_000108_tax_registrations`
  - `tenant_tax_registrations` (UNIQUE(pack_id,jurisdiction)); `tax_codes` += pack_id/pack_version/registration_id; `tax_postings` += registration_id/jurisdiction; indexes; `schema_diff.rs` extra_tables updated.
  - _Requirements: 2.1, 4.1_
- [x] 4. Registration service — `src/tax/registrations.rs`
  - `list_packs`, `list_registrations`, `enable_registration` (role accounts via `upsert_account`, code upsert with ownership-conflict), `disable_registration`, `upgrade_registration` (retires dropped codes), `resolve_tax` (home country from `workspace_preferences`).
  - _Requirements: 2.1–2.5, 3.1–3.4_
- [x] 5. Provenance columns on TaxCode + postings meta
  - `types.rs` Option fields; `service.rs` SELECT/row mapping; `expand_taxed_entry` stamps `jurisdiction`/`registration_id`; `projections.rs` persists them; `tax_report` `registration_id` filter.
  - _Requirements: 4.1, 4.2_
- [x] 6. REST endpoints + copilot tools
  - `GET /tax/packs`, `GET|POST /tax/registrations`, `DELETE /registrations/{id}`, `POST /registrations/{id}/upgrade`, `GET /tax/resolve`; tools `list_tax_packs`/`list_tax_registrations`/`enable_tax_pack`/`resolve_tax`; `tax_report` `registration_id` param.
  - _Requirements: 2.1–2.5, 3.1, 5.1, 5.2_
- [x] 7. Unit tests — pack validation/materialize (incl. effective-window filtering, role mapping), provider registry + IN resolve cases (intra/inter/export/unknown-both), UK/EU supply matching. `cargo test` + `clippy -D warnings` green.
  - _Requirements: all_
- [ ] 8. Container schema proof — `tests-container` run requires Docker (skipped locally; `schema_diff.rs` updated for CI).

## Progress Log

- 2026-09-27 — Tier A + B implemented end-to-end: 6 bundled packs, provider registry with IN override, registrations service, additive REST + copilot tools, provenance on postings. Default suite green (99 tests); container suite awaits Docker in CI.
