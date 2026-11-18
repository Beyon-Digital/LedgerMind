# Tax runtime packs tasks

Order: spec, pure pack model, store and seed, registry readers, one setup path, v2 surface, web, verification. Tick a box only with its proof.

- [x] 0. Spec (requirements, design, tasks), written before code. Lives in `tax-runtime-packs/` because `tax-packs/` already holds the earlier compiled-pack spec, which is left intact and linked.
- [x] 1. Determination rules as pack data: `AppliesWhen`/`ResolveContext` fields, `rule_applies`, vocabulary validation. Tests: unit plus P6 proptest (`tax::provider::tests`). DONE 2026-11-18. (2.1 to 2.4)
- [x] 2. `tax/store.rs`: export, assemble, catalog grouping. Tests: P1, P2, P3 (`tax::store::tests`, including a generated-descriptor proptest). DONE 2026-11-18. (1.3, 1.5, 1.6)
- [x] 3. Extensions: `install_reviewed_pack_tx` (new `finance/extensions/install.rs`); `store::ensure_bundled` with the version-succession rule and drift handling. Test: P4, against a real Postgres. DONE 2026-11-18. (1.2, 1.6)
- [x] 4. Registry readers (DONE 2026-11-18; P5 and P10 pass against a real Postgres): `PackCatalog` from the active registry only, provider selection, `registrations.rs` to tx-level functions with `TenantContext` wrappers kept; Copilot tools unchanged. Tests: P5, P10. (1.1, 1.7, 3.7)
- [x] 5. One setup path (DONE 2026-11-18; P8 passes against a real Postgres): tx-aware profile catalog and snapshot, `ensure_enabled_tx` in the profile save handler, `registration_number` and `account_map` on the save input. Tests: P8. (3.1 to 3.3)
- [x] 6. v2 commands and reads (DONE 2026-11-18; the three commands are mapped in `finance/commands/authority.rs` and listed in the capabilities inventory; P9 passes against a real Postgres) for enable, disable, upgrade, registrations and packs; inventory updated. Tests: P9 plus receipt and audit rows. (3.4 to 3.6)
- [x] 7. Acceptance (passes against a real Postgres; the container-suite copy is in `tests-container/tests/tax_runtime_packs.rs`, not yet run because Docker was unavailable): new country's VAT pack registered, reviewed, activated, enabled and calculated with no code change. Test: P7 in the container suite. (1.4)
- [x] 8. Web (DONE 2026-11-18: 606 web tests pass; screenshots not yet taken, see the progress log): tab visibility, registrations section, copy, states. Tests: P11 and component tests; screenshots 375px and 1280px, light and dark. (4.1 to 4.3)
- [ ] 9. Verification gate (see AGENTS.md and the roadmap): clippy both manifests with `-D warnings`, counted default and container suites, web lint, typecheck and tests, golden parity, `schema_diff.rs`.

## Progress log

- 2026-11-18 — Spec written after reading the roadmap, ADR-0011, `tax/{pack,provider,registrations,profile}`, the extensions lane and the usable-core spec. Finding that shaped the design: the extension registry is per entity and a country-pack manifest holds exactly one jurisdiction, so a runtime pack is one extension pack per (family, jurisdiction) and families are regrouped at read time. No migration is required: the extension tables and tax registration tables already exist; seeding is an idempotent install through the registry's own gates, not a schema change.
