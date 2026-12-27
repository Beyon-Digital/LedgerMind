# AGENTS.md

## Active Finance OS hard-cutover directive — 5 October 2026

For finance architecture, migration, parity remediation, and legacy cleanup,
start at `docs/finance-os/README.md`, then read
`docs/finance-os/adr/0010-finance-only-hard-cutover.md` and
`docs/finance-os/hard-cutover/{REVIEW,HANDOFF,ACCEPTANCE,KICKOFF}.md`.
The owner explicitly requires a hard migration to one canonical finance runtime,
not indefinite parallel old/new modules. `hard-cutover/tasks.json` is the sole
state ledger for that program; the previous Finance OS ledgers are historical
baseline evidence, not proof that hard cutover is complete.

This directive supersedes the legacy financial GraphQL/v1 compatibility and
indefinite legacy-code retention requirements below and in earlier handoffs.
Port supported callers and useful assertions, rehearse migration, then retire
old financial routes/writers/projectors/tools/clients and fallback flags. Do not
revive Relay, gRPC, or a second frontend/cache stack for this work. Working
nonfinancial services and durable conversation/SSE infrastructure are not
obsolete merely because their URLs or directories predate Finance OS.

Preserve exact money, immutable event/audit history, tenant isolation, source
IDs, idempotency/provider receipts, applied migration semantics, and all other
financial invariants. No production reset or unapproved data purge. Final
release requires canonical API/worker/client integration and independent tests
on the cleaned executable. The review PR contains instructions and planning
validation only; it does NOT implement these runtime fixes.

The following sections describe the reviewed repository baseline and retained
tooling/invariants. Where legacy compatibility conflicts with the directive
above, ADR-0010 and the hard-cutover handoff take precedence.

Unified FinOps Engine — a single Rust service (`apps/core`) serving the GraphQL
perimeter, native CQRS ledger, document vault, realtime `/ws/chat`, and the
dsir-backed AI copilot. Frontend: a Vite + React SPA in `apps/web/src` (entry
`src/main.tsx`), using @tanstack/react-query over the REST perimeter — the
GraphQL contract stays frozen for existing clients. Architecture source of
truth: `docs/prd.md`; UI rules: `docs/ui-spec.md`.

## Workspace layout & toolchains

Non-Node packages are bridged into Turbo via `package.json` script shims —
always run tasks through the shim (or `turbo run`), which maps to the native
toolchain:

| Package | Path | Toolchain | Notes |
|---|---|---|---|
| `@finops/core` | `apps/core` | Rust/cargo | axum + SeaORM + async-graphql + dsir 0.1.1; replaces former `apps/api` (FastAPI) + `apps/ledger` (gRPC stub) |
| `@finops/web` | `apps/web` | Node | Vite + React + @tanstack/react-query (`src/`); REST perimeter client (`src/lib/accounting-api.ts`), tenant-scoped query keys (`src/lib/query.ts`). The legacy Next.js/urql `app/` + `components/` + `lib/` trees and their deps were deleted in the hard cutover (HC11-B) after their contract fixtures were ported onto `src/` — the `src/` + `packages/api-client` TanStack stack is the single client surface |
| `@finops/ui` | `packages/ui` | Node | Consumed as raw TS source (`main: ./src/index.ts`); no emit step; `build` is `tsc --noEmit` |
| `@finops/ui-native` | `packages/ui-native` | Node | Native counterpart of `@finops/ui` — same component contracts rendered with React Native + `react-native-svg` glyphs; consumed as raw TS source by `apps/mobile` |
| `@finops/mobile` | `apps/mobile` | Node (Expo) | Expo SDK 57 + Expo Router; 4-tab bottom bar + custom left **drawer** for secondary entries (per `docs/ux-v2/design-map.json` compact spec), SecureStore token storage, `expo/fetch` SSE for Copilot run events, same tenant-scoped TanStack Query keys as the web app |
| `@finops/config` | `packages/config` | Node | Shared eslint/prettier/tsconfig presets |

- Package manager is **npm** (`packageManager: npm@10`). All deps are
  **exact-pinned** — don't introduce ranges.
- Run JS/TS tasks from repo root or the package dir: `npx turbo run lint
  --filter=@finops/web`, etc.
- Mobile (`apps/mobile`): `npm install` at the ROOT (workspaces), then from
  `apps/mobile`: `npx tsc --noEmit` (typecheck), `npx jest` (unit/component
  tests, jest-expo preset), `npx expo export --platform android` (bundling
  smoke check), `npx expo start --dev-client` (dev builds — native modules
  like SecureStore/expo-auth-session do NOT run in Expo Go). EAS builds use
  `eas.json` profiles (`development`/`preview`/`production`); `ios/` +
  `android/` are CNG-generated, never commit them. Install Expo packages
  ONLY via `npx expo install` from `apps/mobile`.

## apps/core specifics (Rust)

- Config is env-only and **fail-fast**: `GLOBAL_CATALOG_{HOST,PORT,DB,USER,PASSWORD}`,
  `TENANT_POOL_*` (same suffixes), `JWT_SIGNING_SECRET`,
  `COPILOT_LM_PROVIDER` (`mock`|`azure_openai`; azure needs four
  `AZURE_OPENAI_*` vars), `AZURE_STORAGE_ACCOUNT_{NAME,URL,KEY}` (vault),
  `REDIS_URL`. Media bucket: `MEDIA_STORAGE_BACKEND` (`local`|`azure`;
  default `azure` when the vault envs are set, else `local`),
  `MEDIA_STORAGE_ROOT`, `MEDIA_CONTAINER` (default `media`),
  `MEDIA_MAX_UPLOAD_BYTES` (default 25MiB).
  Optional: `FINANCE_SECRETS_KEY` (32-byte base64) enables the bank-detail
  vault (`commercial.bank_detail.store`, `banking.account.store_details`) and
  payment-run export and download; unset, all of them fail closed.
  Optional email (2c-9): the app holds no mailbox login. `core-worker` reads and
  sends through a mail gateway (`finance/integrations/mail_gateway.rs` documents
  the HTTP contract), set in admin Settings (`mail_gateway`) or with
  `MAIL_GATEWAY_URL` and `MAIL_GATEWAY_TOKEN`; unset, queued documents wait
  and new ones are refused (`email_not_configured`).
  Customer documents (`finance/documents_out/`) also need, on the API and on
  `core-worker` with the same values, `DOCUMENT_LINK_SECRET` (32 or more random
  characters; signs links, and changing it closes every link already sent) and
  `PUBLIC_APP_URL` (the web app's https address; links open at `/d/{token}`).
  Either unset, links and email are refused and queued email waits.
  Email-in is off unless `INBOUND_EMAIL_AUTHSERV_ID` is set (the only
  `Authentication-Results` writer trusted): then `INBOUND_EMAIL_ADDRESS` (each
  workspace's address is `<local>+<token>@<domain>`, also read by the API to
  show it) is required, `INBOUND_EMAIL_POLL_SECS` is 10-3600 (default 60), a
  bad value stops `core-worker` at boot, as does combining it with
  `FINANCE_WORKER_TENANTS`; it also needs the media backend.
  Optional live model evals (2e-6, `core-worker` only, off by default):
  `LEDGERMIND_EVAL_LIVE` (`1`/`true`/`yes`/`on` binds the live adapter to the
  platform provider; anything else ends every eval run FAILED
  `eval_model_unbound`), `LEDGERMIND_EVAL_LIVE_TENANTS` (UUID CSV of the
  workspaces allowed live calls; unset = none, `eval_live_not_enabled_for_tenant`;
  unparsable = every run `eval_live_tenants_invalid`). Live mode needs
  `FINANCE_WORKER_LEASE_MS` >= 120000, else every run ends
  `eval_lease_too_short` (a startup warning names the lease). The other
  refusals are `eval_provider_unconfigured`, `eval_provider_mismatch` (the run's
  provider must be the `provider_id` `GET /api/v1/copilot/models` lists),
  `eval_model_not_in_catalog`, `eval_case_question_missing` and
  `eval_model_build_failed`. `LEDGERMIND_EVAL_TENANT_DAILY_TOKENS` (API;
  positive integer, default 10000000) caps a workspace's eval tokens over a
  rolling 24 hours (queued and running runs hold their whole `max_tokens`
  whatever their age): queueing past it is FORBIDDEN `eval_tenant_ceiling:<n>`.
  Every worker registers the eval job, so every `core-worker` that can claim a
  workspace's jobs needs the same eval settings.
  Runbook: `docs/finance-os/operations/live-evals.md`.
  Optional AI credits (metering, API and `core-worker`):
  `AI_CREDITS_ENFORCE` (default on; `off|0|false|no` turns the out-of-credits
  refusal off, metering and the ledger stay on), `AI_CREDITS_SIGNUP_GRANT`
  (credits a new account starts with, decimal, default 100) and
  `AI_CREDITS_MIN_RESERVE` (a priced run is refused below this balance,
  default 0). Credits are an exact decimal (`NUMERIC(20,6)`), never money and
  never a float; rates live on the AI provider rows. An operator's `credits`
  setting, once stored, wins over all three. Runbook:
  `docs/finance-os/operations/ai-credits.md`.
  AI records: every model call is recorded, sealed with a per-workspace key under
  `ADMIN_SECRETS_KEY` (a local installation makes its own key in its data
  folder), and refused when it cannot be (`src/ai_records/`). Wrap every new
  model call in `ai_records::attributed`: a call that names nobody is refused.
  Relayed calls are recorded too, under the account. Runbook:
  `docs/finance-os/operations/ai-records.md`.
  Enterprise controls (`src/enterprise/`, `/api/v2/workspace/*`): custom roles,
  duty conflicts, exports, API keys, webhooks. Capabilities are decided in
  `finance/authorization/resolve.rs` only; check `ctx.has_capability`, never a
  role name, and use `ctx.is_owner()` where only the owner may act.
  `wire::resolve` refuses API keys; only commands and reads accept them. A new
  secret column in a workspace table goes in `enterprise::exports::SECRET_COLUMNS`.
  `API_KEY_RATE_PER_MIN` (API; default 120) limits each key on each process.
  Runbook: `docs/finance-os/operations/enterprise-controls.md`.
  Client migration (`src/finance/client_import/`, `/api/v2/finance/imports`) brings
  books in from Tally, Zoho Books and QuickBooks; `src/finance/migration/` is
  something else (moving a workspace between versions). A lane whose work can be
  slow runs it with `finance/jobs/beside.rs`, never inside the pass. Runbook:
  `docs/finance-os/operations/client-migration.md`.
  Optional live web tools (`web_search`, `web_fetch`, `exchange_rate`; on by
  default): `COPILOT_WEB_TOOLS=off` removes all three from every run.
  `WEB_SEARCH_PROVIDER` (`brave`|`duckduckgo`) and `BRAVE_SEARCH_API_KEY`
  choose the search backend (Brave when its key is set, else keyless
  DuckDuckGo). Every request goes through `admin::net` (https, port 443, public
  addresses only, pinned DNS, redirects re-validated). The coverage of app
  actions by copilot tools is `docs/finance-os/copilot-tool-coverage.md`,
  generated by `scripts/copilot-tool-coverage.py` (`--check` fails when stale).
  Importing `core_lib` needs none of these; starting the binary does.

- REST perimeter post-HC11: financial routes are the canonical
  `/api/v2/finance/*` (commands `/api/v2/finance/ops`, typed reads
  `/api/v2/finance/reads/*`, meta `/api/v2/finance/{capabilities,outcomes}`).
  Retained non-financial v1 surface: `/api/v1/copilot/*` (engine delegates:
  chat/sessions/suggest/suggestions/reconciliations/automations, plus tools +
  tools/invoke), `/api/v1/media*`, `/api/v1/preferences` (workspace settings
  GET/PUT), `/api/v1/local/*` (local binary only), `/health`. The legacy
  financial `/api/v1/*` routes (accounts/journal-entries/reports/ledger/tax/
  contacts/overview) were deleted in HC11 — do not re-add them.
  Unlike `/graphql`
  these return real 401/403s; scope gates: `ledger:read|write`,
  `tax:read|write`, `media:read|write`, plus `copilot:write` on the mutating
  copilot delegates (chat/suggest/accept/reconciliations/automations — the
  read delegates stay tenant-membership-gated like the GraphQL guards).
  Copilot tool invocations audit
  `TOOL_INVOKED` before dispatch; ledger effects still pass through
  `command_gate`, which forwards journal actions to `act_gate::submit_journal`
  (canonical-only since HC11).
- Triggered agent runs (`agent.run`) run in the worker, never in an API
  process. `copilot/conversations/lane.rs` is a `core-worker` lane
  (`standard_host`) that claims `agent.run` jobs (a first job creates the run, a
  continuation `{run_id}` resumes it after an approval, rejection or expiry),
  holds each lease with a 15 s heartbeat and drops the execution if it is lost,
  and returns from a pass without waiting for the model. A job reclaimed after a
  crash finds its run `running` and ends it `interrupted`; a model turn is never
  replayed. `agent.run` rows are excluded from every tenant-wide live-lease
  counter (generic, banking, migration) and from the unfiltered claim. Env, read
  next to `FINANCE_WORKER_*` and validated at boot: `FINANCE_AGENT_RUN_CONCURRENCY`
  (default 2, 1..=8, whole process), `FINANCE_AGENT_RUN_TENANT_CONCURRENCY`
  (default 1, 1..=the process limit) and `FINANCE_AGENT_RUN_DRAIN_SECS` (default
  30, 0..=300): a stopping `core-worker` (and `--once`) waits that long for runs
  in flight, then fails the rest as `interrupted` and finalises their jobs.
  Tests that need a scripted model build the host with
  `jobs::standard_host_with_runner`.

- Tax packs are runtime data (`.kiro/specs/tax-runtime-packs/`): `apps/core/src/tax/store.rs`
  maps a pack to extension `COUNTRY_PACK` rows (`tax.<family>.<jurisdiction>`) and
  seeds the six bundled packs per entity through the registry's own gates. Tax
  reads only `ACTIVATED` packs; registrations are enabled, disabled and upgraded
  through `tax.registration.*` (`api/v2/tax.rs`). Do not reintroduce a static pack
  registry.

- Build/test/clippy (ALWAYS with `CARGO_INCREMENTAL=0`):

  ```bash
  cd apps/core
  CARGO_INCREMENTAL=0 cargo test                                   # default suite
  CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml   # Docker-backed
  CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings
  CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings
  ```

- To try the product against a real server without compiling Rust: `scripts/live-stack/`
  (servers built by `rust-release.yml -f suite=binaries`; own project, data and ports).
  Runbook: `docs/finance-os/operations/live-walkthrough.md`.
- The container suite uses testcontainers-rs. Since HC01 the docker probe is
  **fail-closed**: `SKIP_DOCKER_TESTS=1/true/yes/on` opts out, anything else
  (incl. `=0`) runs the real-DB tests and hard-fails without Docker. A bare
  green run no longer silently skips DB-backed proofs — use
  `scripts/run-suite-counted.py` for the counted gate.
- `tests-container/tests/copilot_evals.rs` is the deterministic copilot eval
  matrix (scripted `dsir::TestCompletionModel`, one shared fixture, spawned
  cases print a PASS/FAIL report) — extend `cases()` when adding tools or
  engine behavior. `perf_bench.rs` holds the statement-count/depth perf
  invariants for the paged reads.
- Shared target dir: `apps/core/.cargo/config.toml` → `target-dir="../../target"`
  and `tests-container/.cargo/config.toml` → `"../../../target"` (repo-root
  `target/`). NEVER remove these — without them two ~4GB dep trees appear.
- Slim profiles in `apps/core/Cargo.toml` (`line-tables-only` dev/test +
  dependency debuginfo off) must stay — full debuginfo ≈10GB.
- Cold build ≈25–45min (dsir→arrow→rig tree). Background long builds:
  `nohup … > /tmp/x.log 2>&1 &` then poll `tail /tmp/x.log; pgrep -x cargo`.
  Never run two cargo processes against the same target concurrently.

## Domain invariants (property-test enforced — don't break)

- Money is exact `Decimal`/Monetary_String over `NUMERIC(28,4)`, rendered ONLY
  through `render::format_money` (exactly 4 fractional digits), except what a
  customer reads (PDF, customer page, email), which prints two decimals through
  `render::format_money_printed` (ADR-0019); timestamps only
  through `render::format_utc_isoformat` (Python isoformat style, `+00:00`).
  Never binary float anywhere.
- AI writes are gated, never direct: every ledger mutation flows through the
  single Command_Gate (`copilot::command_gate`) and the governed write gate
  behind it (`finance/copilot/act_gate.rs`), which scope-checks, audits BEFORE
  forwarding, and delegates to `ledger::commit`. Copilot code never writes
  ledger tables directly. ADR-0011
  (`docs/finance-os/adr/0011-policy-bounded-ai-autonomy.md`) replaces the old
  "advisory-only" wording. The invariant is: every AI write, from chat, REST
  `tools/invoke`, MCP or a triggered run, is judged by the workspace's active
  policy set and recorded before anything is forwarded. ALLOW executes under an
  approval decided by the policy decision (never the requesting principal),
  REQUIRE_APPROVAL waits for a person, DENY is refused. Payment release and
  marking a return filed always need a person (`act_gate::is_floor_operation`),
  and an AI call can never edit a policy set, decide an approval or register an
  automation (`act_gate::excluded_reason`). A new workspace starts on "Review
  everything" (a person approves each write). Do not add any AI write path that
  bypasses the gate.
- Auth failures inside GraphQL become GraphQL errors (context yields no tenant;
  guards raise UNAUTHENTICATED/FORBIDDEN) — never an HTTP 401 short-circuit on
  `/graphql`. The unauthenticated routes are `GET /health` and the three a
  customer opens from a signed link, `/api/v2/public/documents/{token}` (`GET`),
  `/pdf` (`GET`) and `/stop-reminders` (`POST`): each shows or changes only what
  that one link is for, and answers every closed link the same way.
- "Today" for a business date is the workspace's day, from `finance/clock.rs`
  (`clock::today`, or `clock::today_sql!` inside a statement), which reads
  `legal_entity_profile.accounting_timezone`. Never `Utc::now().date_naive()` or
  `CURRENT_DATE`: in India they say yesterday until 05:30. GST filing dates use
  `tax::returns::calendar::today_ist`; stored instants, credit months and
  schedules set in UTC hours stay UTC. The web and mobile apps take both days
  from `@finops/api-client` (`businessToday`, `indiaToday`), never from
  `new Date().toISOString()`.
- Optimistic concurrency: `expected_version` valid range `0..=i32::MAX-1`;
  failure path must not advance the version.
- Tenant isolation runs through `db::routing` (transaction-local `search_path`
  behind the SQL-safe identifier gate). Never interpolate unvalidated schema
  names.

## Wire-parity contract

Golden fixtures captured from the original Python reference live under
`apps/core/tests/golden/` and are replayed by the parity suite: SDL snapshot,
GraphQL request/response pairs (incl. error codes/messages), `/ws/chat` frame
transcripts, health body. Any change that breaks the golden suite is a contract
violation, not a refactor.

## Migrations (two SeaORM sets)

Owned by `apps/core/migrations/{global_catalog,tenant_template}` (raw-SQL
revisions reproducing the historical Alembic head DDL exactly, plus the
fold-in runtime tables). Applied programmatically by the idempotent bootstrap
(`db::bootstrap`) at startup; per-tenant template application wraps
`Migrator::up` in an OUTER transaction whose first statement is
`SET LOCAL search_path TO "<schema>", public` (public REQUIRED for uuid-ossp).
Schema changes are proven by `tests-container/tests/schema_diff.rs` against
the frozen golden fixtures under `apps/core/tests/golden/schema_*.json`
(captured from Alembic before `apps/api` was deleted; treat them as
immutable inputs — regenerate only via git history if ever needed).

## gRPC

Retired. The native command path (`ledger::command::commit` + projections in
one transaction) replaced the old tonic hop; `apps/ledger/proto/ledger.proto`
is archived with the golden fixtures' era. The planned `--serve-grpc-compat`
flag was dropped as unnecessary (documented deviation in
`.kiro/specs/unified-core-port/tasks.md`).

## Spec-driven development

Features live under `.kiro/specs/<feature>/{requirements,design,tasks}.md`
(EARS-format requirements). Each numbered property maps to exactly one
property-based test whose docstring cites "Property N … Validates:
Requirements X.Y" (≥100 iterations, deadline-free proptest). Tick `tasks.md`
checkboxes and append dated Progress Log entries as you implement.

## Style gates

ESLint runs with `--max-warnings=0`; Prettier has `format` check scripts per
JS/TS package. Visual language follows the shared design specification
(`/Users/jai/.agents/DESIGN.md`, ADR-0012); `docs/ui-spec.md` is superseded for
appearance, and its shell, navigation and Copilot sections are retired in favour
of `.kiro/specs/ai-first-surface/` (tabular numerals for financial figures,
status never conveyed by colour alone).

Motion and feedback (ADR-0013, amends ADR-0012): springs, toasts, success
marks and haptics come from the shared presets in `@finops/design-tokens`; see
`docs/design/motion-and-feedback.md`. Money never animates, and bounce never
appears on errors or destructive steps.

Web styling migration (ADR-0012): new screens use Tailwind utilities and the
Radix-based primitives from `@finops/ui/primitives`; legacy CSS stays
unlayered, so it still wins over layered utilities on the elements it targets.
Do not import Tailwind preflight. Class names must come from the token theme in
`packages/ui/src/tailwind.css` (no arbitrary values; icon stroke is
`stroke-icon`). `apps/web/vite.config.mts` is ESM on purpose.
