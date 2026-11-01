# Ledger studio cloud continuation · 26 October 2026

## Cloud continuation after the GitHub handoff

The original handoff below is historical. The exact 58-file checkpoint was
received through draft PR #141 at `dc5d302a8ecfb972a41290329a5dbf82770456d0`.
At the user's request, cloud work was rebased onto freshly fetched main
`553b44c95dc20979defc60c77010af32091aed4b`, which already includes the PR #139
merge. Its PDF extraction and auth recovery are now upstream dependencies,
not unrelated changes imported by this task. The original PR #141 branch has
not been force-pushed. A local pre-rebase ref preserves the handoff and edits.

The current cloud tests use source-built core/worker executables, fresh
`ledger_studio_catalog` / `ledger_studio_tenants` PostgreSQL databases, local
synthetic media, and a scripted loopback OpenAI-compatible provider. This tests
actual HTTP, tools, durable runs, SSE, and Chromium; inference remains simulated.
No Library archive was applied, no user key transferred, and no Mac operated.

Real tests found two backend defects missed by the earlier isolated proofs:
ACTIVE fresh companies lacked a primary book/calendar, and review receipts
ignored changed human corrections under the same key. Cloud fixes and their
regressions are being verified. Historical counts below do not accept this tree.

## Checkpoint and authority

Repository: `Beyon-Digital/LedgerMind`; remote
`https://github.com/Beyon-Digital/LedgerMind.git`.
Local branch: `codex/ledger-studio-main`.
HEAD/base: `bd5981d3b5fc39526674c0b093bd59829c25602e`.
All task changes are an uncommitted UI-only patch atop that base. No task branch,
PR or merge has been published. This checkpoint is source-ready and unvalidated.
The exported manifest supplies exact patch/archive hashes and changed paths.

The user approved cloud continuation without transferring the OpenRouter key.
The user approved task-owned push and merge after completion and verification;
deployment is not authorized. Preserve unrelated changes and draft PR #139.
Do not merge PR #139 or import its Rust/document-extraction program as a shortcut.
Do not force-push or bypass remote protections. Avoid hosted Actions because the
included quota is exhausted; verify rules again before using `[skip ci]` commits.
Skipped CI is unrun, never passing.

Local editing is frozen after this handoff. No Rust command ran on the Mac.
The user declined stopping PartyGames: it was not stopped, suspended,
reprioritized or otherwise changed. The shared auth/DB, Docker daemon, Nyay,
Veil and TermX were left alone. Only the specifically approved bridge connection
was applied to the stopped `ledgermind-studio-core` test container. Both task
containers are confirmed exited; task preview/guard/browser/test jobs are closed.
Retained local sources, data volumes and useful artifacts were not deleted.

## Requirements and actual gaps

| Brief requirement | Current evidence | Cloud work / remaining gate |
| --- | --- | --- |
| Substantial distinctive product UI | Authored overview/shell/auth/settings/Copilot; responsive workbench records; exact-value inspector | Validate this exact main port, not the earlier feature-branch build |
| Original assets/icons/theme | 34 bespoke glyph masters, seven themed vector plates, shared folded-ledger mark; prior light/dark visual review | Render final port; verify aliases/exports and light/dark contrast |
| Auth/onboarding as supported | Main transport/provisioning preserved; three new callback regressions added but unrun | Dev-token authenticated browser, fresh company provisioning; real IdP/OTP unavailable without configured issuer |
| Accounting/navigation/settings | Prior synthetic browser journeys and 196 component tests passed on old base only | Real isolated API/UI account/journal/idempotency/tenant/settings persistence/conflict tests |
| Upload/documents/retry | Prior mocked upload retry only | Real upload/list/download byte checksum; supported image extraction and unavailable/unsupported recovery; main PDF extraction is unsupported |
| Copilot/tools/results | Prior mocked UI result/source/disclosure; three actual free-model protocol calls using a local tool fixture | Real backend durable conversation/run/events/cancel/retry/persistence and tool dispatch; mock evidence stays labelled |
| Integrated live free AI | NOT verified; the earlier calls were not LedgerMind dispatch | Blocked in cloud: no key transfer authorized. No paid model/fallback. Parent must arrange a separately approved live setup before claiming this gate |
| Responsive/keyboard/error/loading | Earlier Chromium desktop/mobile and targeted focus/precision fixes passed | Re-run against final port; no physical soft keyboard, Safari, Tauri or Expo/device pass exists |
| Publish/merge verified result | Correct main remote and scope audited; no push yet | Complete final gates, inspect fresh remote/PR/rules, publish task-only PR and verify merge SHA; no deployment |

Earlier evidence is historical: original base `6fbf3b1` included unmerged PR #139.
It had 196/196 Vitest tests, types/lint/format/build and 8/8 free-guard tests pass.
Synthetic browser raw outcomes were 20/21, then affected fixes 5/6 with a closed
disclosure assertion error, then corrected proof 2/2; zero browser exceptions.
The port to main has **no build, type, lint, format, test or browser pass yet**.
Only source review and `git diff --check` passed. Do not reuse historical totals
as acceptance of this checkpoint.

## Scope of the port

See `docs/ui-redesign/main-port.md`. Twelve conflicts were resolved by preserving
main's backend/auth contracts and adding only the minimum artwork renderer/export
glue. Main's onboarding request/idempotency/poll body is unchanged. Main auth and
email-auth transport APIs are unchanged apart from the task's bounded local
session bootstrap. A private callback promise prevents duplicate PKCE exchange
under StrictMode. Three new callback tests are unrun. Settings now treats an
unavailable local status as retryable and verifies disconnect after refetch.

No Rust, mobile, migration, Cargo, lockfile, workflow, Compose or committed runtime
binary changes are included. Source formatting may need correction before gates.

## Recreate the exact source

Start from the exact base in a fresh cloud checkout, verify the patch SHA256
against `handoff-manifest.json`, then:

```sh
git checkout -b codex/ledger-studio-main bd5981d3b5fc39526674c0b093bd59829c25602e
git apply --check ledger-studio-main-cloud.patch
git apply --index ledger-studio-main-cloud.patch
git diff --cached --check
```

Read `AGENTS.md` and relevant repository instructions first. Install the pinned
Node dependencies with the repository's normal package manager only if the cloud
environment lacks them. Local cache symlinks and installed dependencies are not
exported. Keep checks serialized/bounded. Do not run root `npm run build/test`
blindly: Turbo includes Rust packages. Target the web/shared packages explicitly.

```sh
./node_modules/.bin/tsc --project apps/web/tsconfig.json --noEmit
npm run lint --workspace @finops/web
npm run lint --workspace @finops/ui
npm run lint --workspace @finops/icons
npm run format --workspace @finops/web
npm run format --workspace @finops/ui
npm run format --workspace @finops/icons
npm run test --workspace @finops/web -- --maxWorkers=1 --minWorkers=1
npm run build --workspace @finops/web
node --test scripts/openrouter-free-guard.test.mjs
```

Fix actual failures, including stale main-specific test expectations, and record
commands/results for the exact final tree. Do not broadly change expected values
to conceal product failures. The existing browser script
`scripts/ui-redesign-e2e.cjs` is explicitly synthetic interception, not the real
backend test harness. Its production fixture mode is `UI_STATIC_BUILD=1`.

## Trusted main-compatible Linux runtime

The handoff includes the original ZIP of existing artifact **12270065967**:
`core-linux-amd64-4e2a824b11eb94a3ad7d09c5366b7c8628aa2f87`.
Source `4e2a824b11eb94a3ad7d09c5366b7c8628aa2f87`; successful main run
`39428941993`, publish job `118648584408`. Recorded counted core and real
PostgreSQL gates passed. This is existing CI evidence, not a newly triggered run.

- ZIP: `349222c80ea168279916a07c7a931c09923a95fcf1c69dbf1ba8afa62ac56f9c`.
- Core: `4e25f19940e9f4dcec04781ce2301ed8d10fbf6d218292d15f5f4ee2db627c87`.
- Worker: `4a9788b8f95d3d8712169fec0a35b8ed7acc9d3e42686c9bd07d2219e75f1b3b`.

Source, migrations and Cargo inputs match main base `bd5981d`; its other changes
are the binary-publishing bot commit and workflow maintenance. Verify architecture
and Linux library compatibility before launching. No Rust rebuild is required.
Do not substitute artifact `12272231240`: it includes PR #139's extraction backend
and cannot prove main compatibility.

Use fresh cloud-only PostgreSQL databases, media and synthetic development auth.
Do not copy any local database or old media/environment. Existing Compose and
Dockerfiles invoke Rust builds and shared host services; do not use unchanged.
Launch the verified core/worker directly in the cloud's isolated runtime, not the
Mac Docker containers. Configure catalog/tenant DB settings, synthetic JWT secret,
`CORE_DEV_AUTH=1`, local media and `COPILOT_LM_PROVIDER=mock`. Keep generated test
bearers and signing secrets in process memory; do not print them or inspect full
container environments. Set worker principal/membership only for synthetic
entities and use a narrow tenant allowlist. Investigate fresh primary-book
availability through real reads; do not substitute metadata fixtures and claim
successful onboarding.

The prepared `runtime/real_backend_e2e.py` is an **unrun** synthetic-data HTTP
harness targeting `127.0.0.1:18102`. It keeps development bearers in memory and
records projected results. Review/adapt it for the cloud's port/API contract;
its syntax parses, but assertions/status expectations are unvalidated. It covers
health, auth/tenant denials, provisioning, accounts/journal idempotency,
preferences conflict, media byte roundtrip and unsupported extraction.
Extend it with durable Copilot and actual supported document/worker journeys.

For the real browser, serve the redesigned bundle and a real runtime-config with
the core origin, `local:false`, `desktop:false`, blank external IdP settings.
Mint a synthetic token via `POST /dev/token` and put it directly into the isolated
browser's `ledgermind.access_token`, plus selected tenant in
`ledgermind.active_tenant_id`. Never output the token. Setting `local:true` is
wrong for hosted `core`: `/api/v1/local/session` is absent and bootstrap clears
the bearer. After provisioning, mint a fresh dev token for `result_tenant_id`.
Record that this authenticates a development session, not real OTP/PKCE delivery.

## Live AI boundary and final merge gate

No environment file, OpenRouter key, persistent credential, personal document or
old database is in the handoff. The Mac's earlier guard read the exact protected
Nyay key directly into its own process memory and sent it only to OpenRouter
HTTPS. It is stopped. Three prior calls reported cost 0 but consumed only a local
tool fixture. The key was not copied to LedgerMind configuration and is not
available in cloud. Do not recreate it from logs or search another environment.

The guard's exact free route was publicly reverified today without reading the
key: `dots-studio/dots-3-note-preview:free`, endpoint `atlas-cloud/fp8`; all price
fields zero. Its source still checks fresh metadata per inference request,
enforces exact allowlists/zero ceilings and disables paid fallback. This is not
cloud credential authorization. Mock backend tests may proceed; integrated live
AI remains an explicit gate needing a separately approved setup or a parent
decision about acceptance. Never declare the full brief complete or merge solely
because mocked APIs/protocol fixtures pass.

Before publishing, fetch/inspect current main and existing PRs again. Keep only
task-owned changes, inspect secret scans without printing matches, and respect
protections/checks. After authorized merge, report exact PR/head/merge SHAs and
verify remote state. If a required check or remaining integrated test blocks it,
report the precise blocker rather than merging around it.
