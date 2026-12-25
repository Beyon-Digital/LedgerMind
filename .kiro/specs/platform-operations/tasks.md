# Tasks: platform operations

## Part A. AI model catalogue and pricing (owner: model-prices session)

- [x] A0. Requirements and design for Part A
- [ ] A1. Migrations: `ai_models` with the provider trigger and backfill (000017), `ai_model_prices` append-only (000018), ledger columns (000019)
- [ ] A2. Model catalogue: refresh plan (Property 5), routes, audit (1.x)
- [ ] A3. Per-model prices: in force (Property 3), guards (Property 2), append-only (Property 4), routes (2.x)
- [ ] A4. Metering: model price lookup, cached rate, ledger snapshot (Property 1, Property 6) (3.x)
- [ ] A5. Published list for workspaces, named run refusal, per-model limits (Property 8) (4.x)
- [ ] A6. Relay: name to upstream model, model price, wire API refusal (Property 9) (5.x)
- [ ] A7. `credits` platform setting read by metering (Property 7) (6.x)
- [ ] A8. Container tests: `admin_ai_models.rs` (new), `relay_provider_row.rs` (extended)
- [ ] A9. Docs: `docs/admin/api-contract.md`, `docs/finance-os/operations/ai-credits.md`
- [ ] A10. Checks: `cargo check --lib`, the `cargo test --lib` filters, `cargo clippy --lib -- -D warnings`, `cargo fmt --check`, the two container files

## Part B. Credit pools and firm credits (owner: another session)

## Part C. Plans and subscriptions (owner: another session)

## Part D. AI records and moderation (owner: another session)

## Part E. Admin roles (owner: another session)

## Part F. Health (owner: another session)

## Progress log

- 2026-12-25: A0 written (Part A of `requirements.md` and `design.md`). Parts B to F are headings for their owners.
