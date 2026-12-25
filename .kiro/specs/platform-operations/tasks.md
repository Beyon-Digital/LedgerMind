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

## Part B. The operator platform (owner: model-prices session)

- [x] B0. Requirements and design for Part B
- [ ] B1. `GET /me` with role and capabilities (7.x)
- [ ] B2. Operator roles, `/admins` (Property 10, Property 11) (8.x)
- [ ] B3. Idempotent credit changes, reasons, environment flags (9.x)
- [ ] B4. A person's sessions (10.x)
- [ ] B5. System health (Property 12) (11.x)
- [ ] B6. Firm credit pools (Property 13, Property 14) (12.x)
- [ ] B7. Plan entitlements (Property 15) (13.x)
- [ ] B8. Container test `admin_operations.rs`
- [ ] B9. Docs and checks

## Part C. AI records and moderation (owner: AI records session)

- [x] C0. Requirements and design for Part C
- [ ] C1. Migrations: tenant 000431, catalog 000033 to 000036
- [ ] C2. Keys, sealing, policy, file elision (Properties 16, 17, 18)
- [ ] C3. Observer in the vendored client; every call site attributed; the relay
- [ ] C4. Retention and the purge lane (Property 19)
- [ ] C5. Workspace log, export, retention and report routes (Property 20)
- [ ] C6. Content checks, queue, notes, stopping a person's AI (Property 21)
- [ ] C7. Container test `ai_records.rs`; the relay test now proves the text is sealed
- [ ] C8. Docs, including every text that said the relay stores nothing

## Progress log

- 2026-12-25: A0 written (Part A of `requirements.md` and `design.md`). Parts B to F are headings for their owners.
- 2026-12-25: A1 to A7 and A9 done. Migrations 000017 to 000019; `admin/models.rs`, `admin/model_prices.rs`; `metering::{Tariff, tariff_for, charge, credit_settings}`; `lm::{advertised_models, for_model}`; relay `model_map`, `relay_wire_unsupported`. Properties 1 to 9 pass (256 cases each) in `cargo test --lib -- admin:: copilot::metering copilot::relay copilot::lm copilot::conversations::runner`: 225 passed. The migrations were also applied twice by hand to Postgres 16.
- 2026-12-25: found while building: `dsir::LmUsage` carries no cached-token count, so only relay calls are charged at the cached rate (3.3); a provider edit could list a retired model again, now refused (1.10); a call without a run on Azure recorded the first listed model instead of the deployment it called, which would have priced it wrongly.
- 2026-12-25: A8 done: `admin_ai_models` and `relay_provider_row` pass (1 test each). The container image is older than Postgres 13: use `md5(random()::text)::uuid`, not `gen_random_uuid()`, in catalog SQL.
- 2026-12-25: A10 done: `cargo check --lib`, `cargo clippy --lib -- -D warnings` and `cargo fmt --check` are clean, and `scripts/public-hygiene-check.sh` finds nothing against `feat/firms-stage-1`.
- 2026-12-25: B0 written.
- 2026-12-25: B1 to B7 and the container test are written and NOT ticked. Local builds stopped on the owner's instruction; CI decides. Last local evidence, on the code before the console's contract changes: `cargo test --lib` (admin, copilot, api, auth, firms, workspaces, finance::copilot) 730 passed, Properties 10, 11, 12, 14 and 15 among them; migrations 000020 to 000024 applied twice to Postgres 16. Never compiled: the changes after that run (paged usage, provider changes owner-only, two capability names, `environment_set`, a `null` body read as no reason) and `tests-container/tests/admin_operations.rs`, which holds Property 13. Clippy has not run on Part B.
- 2026-12-25: found by reading, not by a run: Part A left `tests-container/tests/platform_settings.rs` expecting four settings (there are five since `credits`), and `admin_ai_models.rs` called `preflight` with its old arguments. Both fixed, neither run.
- 2026-12-25: C0 written. No local builds: CI compiles and tests.
- 2026-12-25: C1 to C8 are written and NOT ticked: no Rust of Part C has been compiled, tested or linted anywhere yet. What was run: the five migrations applied twice to Postgres 16 with their guards tried (a finished record cannot be rewritten, a request or model cannot be changed, records and events cannot be deleted outside the purge); `cargo fmt --check`; Prettier; the web card test and the two client word tests. Found by reading: `schema_diff.rs` lists every tenant table by name, so the three new ones were added there.
- 2026-12-25: 14.3 and 17.5 (branch `claude/security-fixes`): a file is recognised by its place in a message, and a relayed request is checked whole. Property 18 rewritten, Property 22 added. Not compiled or run yet: CI decides.
