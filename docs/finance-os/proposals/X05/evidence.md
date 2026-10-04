# X05 — Evidence

Lane: `extensions` (exclusive resource: `extension-manifest`)
Branch: `devin/x05-extensions` off `finance-os/integration`
Session: https://app.devin.ai/sessions/2b00d5215c4a4300980bd8f9b4a7f194

## Acceptance criteria → proof

| §25 acceptance | Where proven |
|---|---|
| Unavailable pack not advertised | `x05_unavailable_pack_never_advertised` — REGISTERED pack absent from `list_capabilities` in both SANDBOX and PRODUCTION; ACTIVATED(SANDBOX) pack absent from PRODUCTION query. Advertisement is additionally guarded at read time by `advertise::advertises` (state + scope coverage + compat re-check), not just at activation. |
| Unsupported effective dates block | `x05_unsupported_effective_dates_block_activation` — declared `TAX_RATE` row ends 2024-01-01; `as_of` 2024-06-01 → terminal DENIED `unsupported_effective_dates:TAX_RATE@2024-06-01`; moving `as_of` inside the row's window activates. |
| No arbitrary module SQL under application credentials | Architectural: `ExtensionKind` has exactly two variants (`TRUSTED_MODULE`, `COUNTRY_PACK`); `manifest::closed` deny-unknown-field rejects `sql`/`native`/`plugin` keys at every level (`x05_manifest_denies_unknown_fields_at_every_level`); `TRUSTED_MODULE.module_entry` must be in the compile-time `TRUSTED_MODULES` allowlist (`x05_manifest_rejects_untrusted_kinds` — `untrusted_module:`/`untrusted_kind:` refusals); COUNTRY_PACK must declare empty `schema_ownership`/`migration_ownership` and carry a `jurisdiction` (`x05_manifest_rejects_country_pack_schema_ownership`, `x05_manifest_rejects_malformed_fields`). The registry tables contain no column that can hold code. |

## Requirements → proof

| Requirement | Where proven |
|---|---|
| Versioned manifest (identity, contract version, capabilities, ownership, effects, scopes, schemas, adapters, resources, tests, provenance, compat range) | `types::ExtensionManifest` + `manifest::parse_manifest` closed-schema parse; `x05_register_persists_manifest_and_event` asserts every §15.5 field survives registry → DB → view; `manifest_hash` = SHA-256 over canonical JSON stored on the pack row. |
| Trust tiers | `ExtensionKind`; `x05_trusted_module_round_trip` (compiled module activates without config rows); `x05_manifest_rejects_untrusted_kinds` + `x05_manifest_denies_unknown_fields_at_every_level`. |
| Honest advertisement | `x05_unavailable_pack_never_advertised`, `x05_suspend_stops_advertisement` (SUSPENDED pack disappears from queries), `x05_single_active_version_per_pack` (suspend old version → activate new → only new advertises). |
| Country packs = effective-dated config + source refs + reviewer/version metadata | `extension_pack_config_rows` (PK includes `effective_from`; `source_ref` NOT NULL; reviewed_* all-or-none CHECK); `x05_append_config_extends_effective_window`, `x05_register_persists_manifest_and_event`. |
| Capability gradation | `CapabilityLevel` (Ord + `is_submission_class`); `x05_capability_gradation_sandbox_vs_production` (SANDBOX activates submission-class without provider review; PRODUCTION refuses), `x05_provider_review_unlocks_production`. |
| E-invoicing/payment-file adapters sandbox until review | `x05_capability_gradation_sandbox_vs_production` + `x05_provider_review_unlocks_production` (PRODUCTION + submission-class ceiling requires `provider_review{accepted, jurisdiction match, reviewer_version == reviewed_version}`; wrong jurisdiction or stale reviewer_version deny). |
| Compatibility enforcement | `CompatRange` vs running `CONTRACT_V1 = 1`; `x05_compat_out_of_range_blocks_activation` (recorded `FEATURE_UNAVAILABLE` `compat_out_of_range` receipt; pack stays REGISTERED, no ACTIVATED event, nothing advertised — never partially loaded). Drift honesty: `advertise::advertises` re-checks compat at every read, so a contract bump removes the capability from queries even if the row stays ACTIVATED. |
| Activation = reviewed event | `x05_activation_records_reviewer_provenance` (append-only `extension_activations` row carries reviewer/version/as_of/evidence_ref); `x05_unreviewed_config_blocks_then_review_unlocks`. |
| Idempotency | Same manifest re-registered → `{changed: false}`; drift → recorded `IDEMPOTENCY_CONFLICT` `manifest_drift:p@v` (`x05_manifest_drift_conflicts`); same-scope re-activation → `{changed: false}`; `extension_activations.id` = `digest::activation_identity(command_id, event)` so a retry can't insert twice. |
| Capability gating | `x05_capability_gating` — `audit:read` role is denied all commands (`FORBIDDEN`), `policy:manage` is denied reads; unauthenticated context is denied everything. |

## Gate results (run on this VM)

- `CARGO_INCREMENTAL=0 cargo test` (default suite): **green** — see counts below.
- `CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml`: **green** — `finance_extensions` 19/19/0; full-suite totals below.
- `cargo clippy --all-targets -- -D warnings`: **green** (0 warnings).
- `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings`: **green** (0 warnings).
- `cargo fmt --check`: repo HEAD is not globally rustfmt-clean
  (`finance_agent_grounding.rs`, another lane's file — left untouched);
  all X05 files verified `rustfmt --edition 2021 --check`-clean.
- Docker image exercised: `postgres:11-alpine`
  (`testcontainers-modules 0.12.1` `Postgres::default()`; image present
  and pulled on this box). The separate `postgres:17` image is unused by
  this suite.

Counts (authoritative line for `finance_extensions`; suite tails kept to 80 lines by the runner — every binary exited green):

| Suite | Executed | Failed | Skipped |
|---|---|---|---|
| `cargo test` (default) | all binaries green, exit 0 | 0 | 0 |
| container: `finance_extensions` | 19 | 0 | 0 |
| container: full suite | all binaries green, exit 0 (includes `schema_diff` 1/1) | 0 | 0 |

## Trust-boundary notes

- The registry stores *descriptors*, never code: `manifest` JSONB is a
  closed schema validated at write time; `module_entry` may only name a
  compile-time compiled module in `TRUSTED_MODULES`; there is no
  storage for SQL text, native paths, plugin blobs, or interpreter
  entry points anywhere in the schema.
- `MCP registration ≠ safety` is honoured: registration only inserts a
  pack row; nothing is callable or advertised until reviewed +
  activated + in-compat-range.
- `extension_activations` is strictly append-only (no UPDATE, no
  DELETE) — every activate/suspend is an immutable reviewed event with
  reviewer/version/evidence provenance.
- Compat is enforced twice: at activation (DENIED receipt) and at every
  advertisement read (drift honesty — a contract bump silently removes
  the capability rather than advertising a stale pack).
- One active version per `(entity_id, pack_id)` is a DB invariant
  (`extension_packs_one_active` partial unique index) plus a
  service-level `another_version_active` denial.

## What is NOT claimed

- No real jurisdiction pack content — the IN pack fixtures in tests are
  synthetic and only exercise machinery.
- No untrusted-plugin sandbox — out of scope by §15.5 (separate design).
- No e-invoicing/payment-file provider adapters — the gradation gate
  exists so they can only ever activate in SANDBOX until a provider +
  jurisdiction review is recorded; nothing ships here.
- No worldwide-compliance claim — directory existence is never
  advertised.
