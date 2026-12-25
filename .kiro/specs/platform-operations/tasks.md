# Tasks: platform operations

## Part A. AI model catalogue and pricing (owner: model-prices session)

- [x] A0. Requirements and design for Part A
- [x] A1. Migrations: `ai_models` with the provider trigger and backfill (000017), `ai_model_prices` append-only (000018), ledger columns (000019)
- [x] A2. Model catalogue: refresh plan (Property 5), routes, audit (1.x)
- [x] A3. Per-model prices: in force (Property 3), guards (Property 2), append-only (Property 4), routes (2.x)
- [x] A4. Metering: model price lookup, cached rate, ledger snapshot (Property 1, Property 6) (3.x)
- [x] A5. Published list for workspaces, named run refusal, per-model limits (Property 8) (4.x)
- [x] A6. Relay: name to upstream model, model price, wire API refusal (Property 9) (5.x)
- [x] A7. `credits` platform setting read by metering (Property 7) (6.x)
- [x] A8. Container tests: `admin_ai_models.rs` (new), `relay_provider_row.rs` (extended)
- [x] A9. Docs: `docs/admin/api-contract.md`, `docs/finance-os/operations/ai-credits.md`
- [x] A10. Checks: `cargo check --lib`, the `cargo test --lib` filters, `cargo clippy --lib -- -D warnings`, `cargo fmt --check`, the two container files

## Part B. Credit pools and firm credits (owner: another session)

## Part C. Plans and subscriptions (owner: another session)

## Part D. AI records and moderation (owner: another session)

## Part E. Admin roles (owner: another session)

## Part F. Health (owner: another session)

## Progress log

- 2026-12-25: A0 written (Part A of `requirements.md` and `design.md`). Parts B to F are headings for their owners.
- 2026-12-25: A1 to A7 and A9 done. Migrations 000017 to 000019; `admin/models.rs`, `admin/model_prices.rs`; `metering::{Tariff, tariff_for, charge, credit_settings}`; `lm::{advertised_models, for_model}`; relay `model_map`, `relay_wire_unsupported`. Properties 1 to 9 pass (256 cases each) in `cargo test --lib -- admin:: copilot::metering copilot::relay copilot::lm copilot::conversations::runner`: 225 passed. The migrations were also applied twice by hand to Postgres 16.
- 2026-12-25: found while building: `dsir::LmUsage` carries no cached-token count, so only relay calls are charged at the cached rate (3.3); a provider edit could list a retired model again, now refused (1.10); a call without a run on Azure recorded the first listed model instead of the deployment it called, which would have priced it wrongly.
- 2026-12-25: A8 done: `admin_ai_models` and `relay_provider_row` pass (1 test each). The container image is older than Postgres 13: use `md5(random()::text)::uuid`, not `gen_random_uuid()`, in catalog SQL.
- 2026-12-25: A10 done: `cargo check --lib`, `cargo clippy --lib -- -D warnings` and `cargo fmt --check` are clean, and `scripts/public-hygiene-check.sh` finds nothing against `feat/firms-stage-1`.
