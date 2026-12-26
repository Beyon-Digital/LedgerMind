# Unified Workspaces Implementation Plan (public repo)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One LedgerMind app where each workspace is Local (on-device) or Cloud (ledgerminds.site), with AI always on our servers, sign-in at auth.beyondigital.in, and credits topped up through a private billing service; shipped as `desktop-v0.1.0`.

**Architecture:** The client routes each workspace to the on-device runtime or the hosted API. The hosted core gains a metered AI relay, a generic credit-grant and entitlement interface (no payments code), and external-token sign-in. Payments code lives only in the private infrastructure repo.

**Tech Stack:** Rust (axum, SeaORM, `apps/core`), React + TanStack Query + Vitest (`apps/web`), Expo mobile untouched, Tauri desktop, GitHub Actions release.

**Spec:** `docs/superpowers/specs/2026-12-19-unified-workspaces-design.md`

**Scope:** this plan covers the **public** repo only. Two companion plans are written in the private infrastructure repo and are prerequisites for the hosted go-live: (a) the LedgerMind billing service (checkout, payments webhook, calls the credit-grant interface), (b) the Azure provisioning scripts and runbook for ledgerminds.site. Creating Azure resources, registering the auth client, merging PRs and pushing the tag each need the owner's explicit yes at that moment.

## Global Constraints

- Repo is **public**: no payments code, SDK copy, payments keys, webhook secrets, internal addresses, `.env` contents, customer data or the owner's email in any commit (Task 1 guard runs before every PR).
- AGENTS.md invariants: exact money (`Decimal`, `render::format_money`), append-only audit, tenant isolation via `db::routing`, idempotency keys, all AI writes through the gate, no new financial `/api/v1` route, no Relay/gRPC, exact-pinned dependencies, ESLint `--max-warnings=0`.
- Rust commands always with `CARGO_INCREMENTAL=0`, from `apps/core`; never two cargo runs on one target dir.
- Credits are `NUMERIC(20,6)`, never money, nothing held in flight (`docs/finance-os/operations/ai-credits.md`).
- Web: Tailwind token classes only, primitives from `@finops/ui/primitives`; ADR-0017 limits (money never animates; Home has no in-page primary action).
- Release: tag `desktop-vX.Y.Z` on a commit that is an ancestor of `origin/main`; first tag is `desktop-v0.1.0`.
- Defaults from the spec: hosts `ledgerminds.site` / `api.ledgerminds.site`; 100-credit signup grant; relay stores metering only (replaced on 2026-12-25: it records every call, see `docs/finance-os/operations/ai-records.md`).

## Review Focus

- Relay called with a zero balance and many parallel requests: refused at the minimum reserve and bounded by the per-account concurrency limit (Task 3).
- Credit grant replayed with the same key, or with the same key and a different amount: one grant only; the mismatch is refused (Task 2).
- A person signed out of the cloud opens a Local workspace: books open, Copilot shows a sign-in prompt, nothing errors (Task 7).
- Cloud unreachable while the workspace list loads: Local workspaces still list; Cloud rows show "Cloud unavailable" (Task 6).
- Creating a workspace with a non-India country or currency locally: the chart of accounts, tax pack and fiscal year follow the choice, not the old INR/April defaults (Task 5).

---

### Task 1: Public-repo hygiene guard

**Files:**
- Create: `scripts/public-hygiene-check.sh`, `scripts/test_public_hygiene_check.py`
- Modify: `CONTRIBUTING.md` (one paragraph: run the guard before every PR)

**Interfaces:**
- Produces: `scripts/public-hygiene-check.sh <base-ref>` exits 1 and names the file and rule when the diff against `<base-ref>` adds: a path containing `payments`/`billing-service`; a tracked `.env`; strings matching key/token/secret assignments, `BEGIN .* PRIVATE KEY`, internal hosts other than the auth issuer; the owner's email domain.

- [ ] **Step 1: Write failing tests** in `scripts/test_public_hygiene_check.py` (pytest, temp git repo): `test_blocks_payments_path`, `test_blocks_key_assignment`, `test_blocks_private_key_block`, `test_allows_clean_diff`.
- [ ] **Step 2: Run** `python3 -m pytest scripts/test_public_hygiene_check.py -v`. Expected: FAIL (script missing).
- [ ] **Step 3: Implement** the script with `git diff --name-only/--unified=0 <base-ref>...HEAD` and `grep -E`; print `PUBLIC-REPO-BLOCKED: <rule> <file>` per hit.
- [ ] **Step 4: Run** the tests. Expected: PASS. Then run `scripts/public-hygiene-check.sh origin/main` on this branch. Expected: exit 0.
- [ ] **Step 5: Commit** `git add scripts CONTRIBUTING.md && git commit -m "ci: public-repo hygiene guard"`.

### Task 2: Credit-grant and entitlement interface (hosted core)

**Files:**
- Create: `apps/core/src/admin/billing_interface.rs` (registered in `apps/core/src/admin/mod.rs`; routes mounted in `apps/core/src/api/v2/mod.rs`)
- Create: tenant-independent migration in `apps/core/migrations/global_catalog/` adding `account_entitlements(account_id, entitlement, granted_by, granted_at, expires_at)` and `credit_grant_keys(idempotency_key unique, account_id, amount, created_at)`
- Modify: `apps/core/src/copilot/metering.rs` (expose a grant function); schema-diff extra-table list in `apps/core/tests-container/tests/schema_diff.rs`
- Test: `apps/core/tests-container/tests/billing_interface.rs`

**Interfaces:**
- Produces: `POST /api/v2/billing/credit-grants` body `{account_id: Uuid, amount: String /*decimal*/, idempotency_key: String, reason: String}`; `PUT /api/v2/billing/entitlements/{account_id}` body `{entitlement: String, expires_at: Option<String>}`; `pub async fn grant_credits(db, account_id: Uuid, amount: Decimal, key: &str, reason: &str) -> Result<GrantOutcome, MeteringError>` with `GrantOutcome::{Granted, Replayed}`; `pub async fn has_entitlement(db, account_id: Uuid, name: &str) -> Result<bool, PersistenceError>`.
- Callers must be a `Principal::ServicePrincipal` holding scope `billing:write`; a user principal or an AI call is refused before evaluation.

- [ ] **Step 1: Write failing tests**: `grant_adds_credits_once`, `replay_same_key_same_amount_is_replayed`, `same_key_different_amount_is_refused`, `user_principal_is_forbidden`, `missing_scope_is_forbidden`, `entitlement_set_then_read`, `expired_entitlement_is_false`, `amount_must_be_positive_decimal`.
- [ ] **Step 2: Run** `cd apps/core && CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml billing_interface`. Expected: FAIL (module missing). Needs Docker; `SKIP_DOCKER_TESTS` must not be set.
- [ ] **Step 3: Implement** the migration, functions and routes; the ledger row is a `GRANT`/credit entry in the same append-only credits ledger, unique on the idempotency key.
- [ ] **Step 4: Run** the same command plus `cargo test` (default suite) and `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(core): generic credit-grant and entitlement interface`.

### Task 3: AI relay endpoint (hosted core)

**Files:**
- Create: `apps/core/src/copilot/relay.rs` (mod registered in `apps/core/src/copilot/mod.rs`; route in `apps/core/src/api/v2/mod.rs`)
- Modify: `apps/core/src/copilot/metering.rs`, `apps/core/src/config.rs` (new env: `RELAY_MODEL_ALLOWLIST`, `RELAY_MAX_TOKENS`, `RELAY_RATE_PER_MIN`, `RELAY_CONCURRENCY`)
- Test: `apps/core/tests-container/tests/relay.rs`

**Interfaces:**
- Produces: `POST /api/v2/relay/chat/completions` (OpenAI-compatible chat completion, streaming and non-streaming), bearer = OAuth token. `pub fn relay_router() -> Router<AppState>`.
- Consumes: Task 2 `has_entitlement` is not needed; consumes `metering` settle function and the existing LM binding (`copilot::lm`).

- [ ] **Step 1: Write failing tests**: `rejects_without_token`, `rejects_model_not_in_allowlist`, `clamps_or_rejects_max_tokens_over_ceiling`, `refuses_below_min_reserve`, `rate_limit_returns_429`, `parallel_calls_over_concurrency_limit_get_429` (fire N+1 concurrent, zero balance headroom), `settles_exact_credits_once_per_request_id`, `stores_no_prompt_or_response_text` (assert metering row columns and log capture contain neither).
- [ ] **Step 2: Run** `CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml relay`. Expected: FAIL.
- [ ] **Step 3: Implement** with the scripted `dsir::TestCompletionModel` for tests; limits in a per-account in-memory token bucket plus semaphore; settle after the stream ends, billing errors never fail the call (existing rule).
- [ ] **Step 4: Run** tests and clippy. Expected: PASS.
- [ ] **Step 5: Commit** `feat(core): metered AI relay`.

### Task 4: External sign-in, account linking and CORS (hosted core)

**Files:**
- Modify: `apps/core/src/auth.rs` (first sign-in creates a catalog user row from the token subject and applies `AI_CREDITS_SIGNUP_GRANT`), `apps/core/src/lib.rs` (`cors_layer` already reads `CORE_CORS_ORIGINS`; add loopback desktop origin handling and tests)
- Test: `apps/core/tests-container/tests/external_signin.rs`

**Interfaces:**
- Consumes: Task 2 `grant_credits`. Produces: `pub async fn ensure_account(db, subject: &str, email: Option<&str>) -> Result<Uuid, IdentityError>` (idempotent).

- [ ] **Step 1: Write failing tests**: `first_token_creates_account_with_signup_grant`, `second_token_same_subject_reuses_account_no_second_grant`, `token_with_wrong_audience_is_401`, `cors_allows_configured_origins_and_denies_others`.
- [ ] **Step 2: Run** `CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml external_signin`. Expected: FAIL.
- [ ] **Step 3: Implement** account linking inside `resolve_external_tenant_context`'s caller; no change to the golden GraphQL error behaviour (auth failures stay GraphQL errors on `/graphql`).
- [ ] **Step 4: Run** the new tests, the default suite and clippy. Expected: PASS; golden parity suite unchanged.
- [ ] **Step 5: Commit** `feat(core): link external sign-in accounts and grant signup credits`.

### Task 5: Cloud workspace entitlement and the buy-credits link (hosted core)

**Files:**
- Modify: `apps/core/src/workspaces/http.rs` (`create_workspace` requires entitlement `cloud_workspace`), `apps/core/src/config.rs` (optional `BILLING_SERVICE_URL`)
- Create: `apps/core/src/api/v2/billing_link.rs`
- Test: `apps/core/tests-container/tests/cloud_entitlement.rs`

**Interfaces:**
- Produces: `GET /api/v2/billing/checkout-link?product=<key>` returns `{url: String}` obtained from the configured billing service for the signed-in account; `503 billing_unavailable` when `BILLING_SERVICE_URL` is unset. No payments code, no provider name.
- Consumes: Task 2 `has_entitlement`.

- [ ] **Step 1: Write failing tests**: `create_cloud_workspace_without_entitlement_is_402_with_reason`, `with_entitlement_creates`, `checkout_link_503_when_unconfigured`, `checkout_link_returns_url_from_billing_service` (stub HTTP server).
- [ ] **Step 2: Run** `CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml cloud_entitlement`. Expected: FAIL.
- [ ] **Step 3: Implement** the check and the link endpoint (plain HTTP call with the person's identity, URL taken only from config).
- [ ] **Step 4: Run** tests, the existing workspace tests and clippy. Expected: PASS.
- [ ] **Step 5: Commit** `feat(core): cloud workspaces need an entitlement; buy-credits link`.

### Task 6: Multiple Local workspaces (local runtime)

**Files:**
- Modify: `apps/core/src/local/books.rs` (replace the fixed seed with `create_workspace`), `apps/core/src/local/http.rs`, `apps/core/src/local/embedded.rs`
- Test: `apps/core/tests-container/tests/local_workspaces.rs`

**Interfaces:**
- Produces: `pub async fn create_workspace(registry, spec: NewLocalWorkspace) -> Result<Uuid, IdentityError>` with `NewLocalWorkspace {name: String, country: String, currency: String, fiscal_year_start_month: u8}`; `GET/POST /api/v1/local/workspaces` (local-only, non-financial).
- Existing first-run behaviour is preserved by creating one default India workspace when none exists.

- [ ] **Step 1: Write failing tests**: `creates_two_local_workspaces_with_separate_schemas`, `us_usd_january_workspace_uses_chosen_currency_and_fiscal_year`, `first_run_still_creates_default_workspace`, `list_returns_all_with_storage_local`.
- [ ] **Step 2: Run** `CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml local_workspaces`. Expected: FAIL.
- [ ] **Step 3: Implement** reusing tenant provisioning (`workspaces::provision`) against the embedded database; seed chart and tax pack from the chosen country.
- [ ] **Step 4: Run** tests, the local smoke `node scripts/smoke-desktop-runtime.mjs` and clippy. Expected: PASS.
- [ ] **Step 5: Commit** `feat(local): create and list several local workspaces`.

### Task 7: Per-workspace routing and sign-in in the app (web)

**Files:**
- Create: `apps/web/src/lib/workspace-route.ts`, `apps/web/src/lib/workspace-route.test.ts`
- Modify: `apps/web/src/lib/runtime-config.ts` (add `cloudApiBaseUrl`; keep `apiBaseUrl` for the local/on-origin runtime), `apps/web/src/lib/accounting-api.ts`, `apps/web/src/lib/active-workspace.ts` (`WorkspaceRef` gains `storage: "local" | "cloud"`), `apps/web/src/lib/copilot-api.ts`, `apps/web/src/lib/auth.ts`

**Interfaces:**
- Produces: `export function routeFor(workspace: WorkspaceRef): { baseUrl: string; credential: "local-session" | "oauth" }`; `export async function listAllWorkspaces(): Promise<WorkspaceRef[]>` merging local and cloud with a `status: "ok" | "cloud_unavailable"` per cloud source.
- Consumes: Task 6 `GET /api/v1/local/workspaces`; existing `/auth/workspaces` for cloud.

- [ ] **Step 1: Write failing tests** (Vitest): `local_workspace_routes_to_local_base_with_local_session`, `cloud_workspace_routes_to_cloud_base_with_oauth`, `cloud_outage_still_lists_local_workspaces`, `signed_out_local_workspace_opens_and_copilot_asks_to_sign_in`, `switching_between_kinds_wipes_tenant_caches`.
- [ ] **Step 2: Run** `cd apps/web && npx vitest run src/lib/workspace-route.test.ts`. Expected: FAIL.
- [ ] **Step 3: Implement** `routeFor`/`listAllWorkspaces`; thread `routeFor` through `accounting-api.ts` and `copilot-api.ts` request building; `x-tenant-id` stays per request.
- [ ] **Step 4: Run** `npx vitest run`, `npx eslint . --max-warnings=0`, `npx tsc --noEmit`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(web): route each workspace to its own storage`.

### Task 8: Desktop sign-in binds Copilot to the signed-in session

**Files:**
- Modify: `apps/core/src/local/mod.rs` and `apps/core/src/local/http.rs` (replace manual token paste with session-based binding: `cloud/connect` accepts the OAuth tokens from the app and refreshes them; `PROVIDER_HOSTED` base URL defaults to the relay path), `apps/web/src/lib/auth.ts`, `apps/web/src/features/ask/CopilotConnectionNotice.tsx`
- Test: `apps/core/tests-container/tests/local_cloud_session.rs`, `apps/web/src/features/ask/CopilotConnection.test.tsx`

**Interfaces:**
- Consumes: Task 3 relay path, Task 7 `routeFor`. Produces: `POST /api/v1/local/cloud/connect {access_token, refresh_token?, expires_at}` (existing route, new body), `CloudSession.expires_at: Option<i64>`.

- [ ] **Step 1: Write failing tests**: Rust `expired_session_refreshes_before_model_call`, `disconnect_removes_session_file`; web `signed_out_shows_sign_in_not_error`, `signed_in_binds_copilot_without_manual_token`.
- [ ] **Step 2: Run** both suites. Expected: FAIL.
- [ ] **Step 3: Implement** and set desktop runtime config (`authIssuerUrl`, `authClientId`, `authAudience`, `cloudApiBaseUrl`) from `/runtime-config.json`, filled from environment at launch, never hard-coded.
- [ ] **Step 4: Run** both suites. Expected: PASS.
- [ ] **Step 5: Commit** `feat(desktop): sign in once; Copilot uses the hosted relay`.

### Task 9: Create-workspace choice, storage label and billing screen (web)

**Files:**
- Modify: `apps/web/src/app/WorkspaceCard.tsx`, `apps/web/src/features/workspace/` (create flow; locate the onboarding screen there), `apps/web/src/features/settings/` (credits and billing section)
- Test: `apps/web/src/features/workspace/CreateWorkspace.test.tsx`

**Interfaces:**
- Consumes: Task 6 (local create), Task 5 (`402` reason, checkout link). Copy fixed by the spec: choices "This computer" and "Our servers (team access)"; labels "On this computer" and "On our servers"; Local choice states that Copilot text is sent to our servers.

- [ ] **Step 1: Write failing tests**: `choice_is_required_and_final_notice_shown`, `local_flow_asks_country_currency_fiscal_year`, `cloud_disabled_with_reason_when_offline_or_signed_out`, `cloud_without_plan_shows_upgrade_with_checkout_link`, `workspace_card_shows_storage_label`.
- [ ] **Step 2: Run** `npx vitest run src/features/workspace`. Expected: FAIL.
- [ ] **Step 3: Implement** with token-theme Tailwind classes and `@finops/ui/primitives`.
- [ ] **Step 4: Run** `npx vitest run`, lint (zero warnings), `npx tsc --noEmit`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(web): choose where a workspace's data lives`.

### Task 10: Home and Copilot surface (ADR-0017 compliant)

**Files:**
- Modify: `apps/web/src/features/home/HomePage.tsx`, create `apps/web/src/features/home/NeedsYouCard.tsx`, modify `apps/web/src/app/CopilotDock.tsx`, `apps/web/src/features/ask/CopilotWelcome.tsx`, `apps/web/src/features/ask/ProposalSummary.tsx`
- Test: `apps/web/src/features/home/HomePage.test.tsx`, `apps/web/src/features/ask/ProposalSummary` tests

**Interfaces:**
- Consumes: `lib/needs-you-hooks.ts` (existing read). Produces: `<NeedsYouCard />` listing up to five rows with a plain-words reason and a count; no primary action on Home (the shell's labelled Copilot control stays the way in).

- [ ] **Step 1: Write failing tests**: `needs_you_card_is_above_money_tiles`, `rows_show_reason_text`, `empty_state_is_calm`, `home_has_no_primary_button`, `approval_card_states_change_rule_and_undo`.
- [ ] **Step 2: Run** `npx vitest run src/features/home src/features/ask`. Expected: FAIL.
- [ ] **Step 3: Implement**; shell Copilot control keeps its label and gains a visible keyboard hint; welcome leads with ranked prompts. Money never animates.
- [ ] **Step 4: Run** full web tests, lint, tsc, then a local run and screenshots of Home, Copilot and the approval card at 1280px and 390px.
- [ ] **Step 5: Commit** `feat(web): Needs you first and a clearer Copilot entry`.

### Task 11: Merge gate and desktop release

**Files:**
- Modify: `apps/desktop/src-tauri/tauri.conf.json` only if the version is not `0.1.0`; `docs/deployment/local-desktop.md` (storage choice and hosted variables, names only)

- [ ] **Step 1: Run** the guard `scripts/public-hygiene-check.sh origin/main`, then web lint/tests/build and `cd apps/core && CARGO_INCREMENTAL=0 cargo test && CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings`. Expected: all pass, guard exits 0.
- [ ] **Step 2: Ask the owner** before opening the PR; then push the branch, open a draft PR to `main`, bind it with the PR tools, read CI.
- [ ] **Step 3: Verify the hosted side is live** (`GET https://api.ledgerminds.site/health` returns 200, a test account can sign in, a relay call settles credits). Do not tag until this holds.
- [ ] **Step 4: Ask the owner** before merging, then before `git tag desktop-v0.1.0 && git push origin desktop-v0.1.0`. Watch the run: source, finance acceptance (up to ~3h), every platform build, draft release.
- [ ] **Step 5: Verify the draft**: installer set and checksums for macOS, Windows and Linux are present, install one, create a Local and a Cloud workspace, run Copilot. Ask the owner before publishing the draft.

## Self-review notes

- Spec coverage: workspace model (T6, T7, T9), routing (T7), sign-in (T4, T8), AI relay and credits (T3, T8), payments boundary (T2, T5; private billing service in the companion plan), hosted deployment (companion private plan; go-live check in T11), product surface (T10), release (T11), hygiene (T1).
- File names marked "locate" (`features/workspace/`, settings section) must be confirmed by the implementer from the repo; they are the only unverified paths.
