# Contributing to LedgerMind

This guide links to normative docs rather than duplicating them: read
[`AGENTS.md`](./AGENTS.md) first — it is the authoritative workspace/toolchain
reference.

## What this repo is

A polyglot monorepo: a single Rust service (`apps/core`) serving GraphQL +
REST + WebSocket + MCP perimeters over PostgreSQL, a Vite/React SPA
(`apps/web`), an Expo mobile app (`apps/mobile`), a Tauri desktop shell
(`apps/desktop`), and shared TS packages (`packages/*`). npm workspaces +
Turborepo at the root; cargo builds under `apps/core`.

## Environment prerequisites

| Tool | Version | Source of truth |
|---|---|---|
| Rust | `1.97.1` (pinned, `rustfmt` + `clippy` components) | `apps/core/rust-toolchain.toml` — rustup installs it automatically |
| Node | `>=18` (CI uses 22) | `package.json → engines` |
| npm | `npm@10` — `packageManager` field; **exact-pinned deps only** (`save-exact=true` in `.npmrc`) | `.npmrc` |
| Docker | required for `tests-container` (testcontainers-rs) | suite skips cleanly without it — a skipped run is not proof |
| Python 3 | for repo scripts/inventory tooling | — |

No global tool installs are needed for build/test. `npm install` at the repo
root installs all JS workspaces (`package-lock.json`); `cargo` fetches Rust
deps on first build.

## Build & test commands (verified against current manifests)

Always run commands sequentially — the whole Rust workspace shares one
`target/` dir at repo root (`apps/core/.cargo/config.toml`); never run two
cargo processes against it, and **always set `CARGO_INCREMENTAL=0`**.

```bash
# Rust core — from apps/core
CARGO_INCREMENTAL=0 cargo fmt --check
CARGO_INCREMENTAL=0 cargo test
CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings

# Docker-backed container suite (migrations, schema-diff, races, evals)
docker info >/dev/null   # required — the suite silently skips without Docker
CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml
CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings

# JS/TS — from repo root (turbo shims call into each package)
npm install
npx turbo run lint --filter=@finops/web     # ESLint --max-warnings=0
npm run test -w @finops/web                 # vitest
npm run build -w @finops/web                # vite build

# Mobile — from apps/mobile
npx tsc --noEmit                            # typecheck
npx jest                                    # unit/component tests (jest-expo)
npx expo export --platform android          # bundling smoke check
# npx expo install <pkg>  — the ONLY supported way to add Expo packages
```

Notes:

- A cold Rust build takes ~25–45 min (dsir→arrow→rig tree). Background it:
  `nohup … > /tmp/build.log 2>&1 &` and poll `tail`/`pgrep -x cargo`.
- `cargo fmt --check` currently reports **pre-existing drift in 8 files**
  (listed in `docs/finance-os/baseline.json` `known_gaps`). Format only files
  you touch; do not bundle a whole-repo reformat into a change PR.
- `apps/web` is only the Vite + TanStack `src/` app — the legacy
  Next.js/urql `app/`, `components/`, `lib/` trees were deleted in the
  Finance OS hard cutover (HC11-B); their surviving contract fixtures were
  ported onto `src/` (see `docs/finance-os/hard-cutover/evidence/hc11-frontend-deletion.md`).
- Per-package `npm run format` runs `prettier --check` where defined.

## Running locally

Two supported paths (details in AGENTS.md + `docker-compose.yml` comments):

1. **Dockerized dev** — `docker compose up core web` builds the core image
   (`apps/core/Dockerfile`) and serves the SPA on `http://localhost:5198`
   (API on `:8101`). Requires the shared local `postgres` and
   `zealous_fermat` redis containers the compose file documents, plus the two
   databases (`global_catalog`, `tenant_pool`) — core self-migrates them.
2. **Headless local runtime** —
   `cd apps/core && cargo run --bin ledgermind-local --features local,ocr -- --data-dir <dir> --web-dir apps/web/dist`
   runs the whole product on `127.0.0.1` with embedded PostgreSQL (downloaded
   on first boot). `npm run build -w @finops/web` first to produce `dist/`.
   OCR models: `bash scripts/fetch-ocr-models.sh` or `LEDGERMIND_OCR_MODELS_DIR`.

For API-only work, run the `core` binary against a dockerized Postgres with
`CORE_DEV_AUTH=1` (mints dev tokens via `POST /dev/token`) — env var names
and values live in AGENTS.md "apps/core specifics". **All configuration is
env-only and fail-fast; never commit real values.** The canonical OAuth
sign-in loop additionally needs the external BeyonDigital auth service — use
`CORE_DEV_AUTH=1` when it isn't running.

Desktop: `npm run prepare-runtime -w @finops/desktop` (stages web build +
sidecar via `scripts/prepare-desktop.sh`), then `npm run build -w
@finops/desktop` (needs system webkit2gtk dev libs).

## Conventions you must follow

- **Spec-driven development** (`.kiro/specs/<feature>/`): features have
  `requirements.md` (EARS format), `design.md`, `tasks.md`. Each numbered
  property maps to exactly one proptest (`≥100` iterations, deterministic
  seeds, docstring citing "Property N … Validates: Requirements X.Y"). Tick
  tasks + dated progress-log entries as you implement.
- **Domain invariants** (property-test enforced — see AGENTS.md): money is
  exact `Decimal`/Monetary_String rendered only via `render::format_money`;
  all ledger mutations go through the copilot Command_Gate; tenant isolation
  via `db::routing`; no binary floats; golden wire-parity fixtures are
  contract, not refactor targets.
- **Migrations**: raw-SQL SeaORM revisions under
  `apps/core/migrations/{global_catalog,tenant_template}` applied by the
  idempotent `db::bootstrap`. Finance OS program IDs are allocated centrally
  in `docs/finance-os/migrations.json` — never reuse a number or edit an
  applied migration. See `versioning-and-upgrade.md` for rollout discipline.
- **Exact-pinned JS deps** (`.npmrc save-exact=true`, `engine-strict=true`):
  commit `package-lock.json`; no semver ranges.
- **No secrets in the tree**: config is env-only. Reference env var *names* in
  docs, never values; `.env`-style files are git-ignored for a reason.

## Finance OS program

The `finance-os-hard-cutover/integration` program (normative spec:
`docs/finance-os/hard-cutover/HANDOFF.md`, task ledger:
`docs/finance-os/hard-cutover/tasks.json`) delivers the hard cutover to one
canonical finance runtime. The earlier-wave program docs (`PLAN.md`,
`handoff.md`, archived `archive/TASKS.md` + `archive/progress.json`,
`execution-plan.json`) are historical evidence, not current guidance.
Contributors branch off `finance-os-hard-cutover/integration` with draft PRs
back to it and must respect the lane/allowed-path rules assigned by the
controller.

## Pull-request conventions

- PRs are opened **as drafts** in this repo.
- Keep changes scoped; match surrounding style; no unrelated reformatting.
- CI: `.github/workflows/rust-release.yml` runs clippy+tests+release build on
  Rust-core path changes; `desktop-release.yml` builds desktop bundles on
  `desktop-v*` tags. Evidence expectations for Finance OS work are in
  handoff §22.4 (`docs/finance-os/proposals/<TASK>/evidence.md`).

## Getting help

- Architecture: `docs/prd.md`; UI rules: `docs/ui-spec.md`; CI: `docs/rust-ci.md`.
- Security reports: see `SECURITY.md` (proposed: `oss/security-policy.md`) —
  do not open public issues for vulnerabilities.

## Public repository hygiene

This repository is public. Before opening a pull request, run
`scripts/public-hygiene-check.sh origin/main`. It blocks payments or billing
code, environment files, keys and tokens, private-key blocks, internal
`beyondigital.in` hosts (the auth issuer is allowed) and personal addresses.
Deployment parameters and secrets belong in the private infrastructure
repository or the cloud secret store, never here.
