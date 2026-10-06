# HC10-D — Public-surface gap closure (post-integration)

Branch `finance-os-hard-cutover/hc10d-gap-closure`, base `finance-os-hard-cutover/integration` @ `ce7ead6`.

HC10-C (`hc10-domain-coverage.md`) proved three reachability gaps after the
HC04–HC09 integration: 9 implemented `migration.*` operations with no public
mount, no canonical replacement for the retiring `POST /api/v1/accounts` write
(RM-02), and no packaged `core-worker` artifact. This document is the closure
record — every mount verified by reading the actual router registrations and
driven by `tests-container/tests/v2_operator_surface.rs` through the mounted
router (not the service layer).

## Gap 1 — mounted `migration.*` ops (9 + status + read)

`api/v2/domains/migration.rs` mounted only `open, expand, verify, activate,
rollback, resume` (the bare-chain ops the HC08 cutover lane needed). The
operator-plane surface in `finance/migration/service.rs` is now mounted
completely, following the `wire::command(state, headers, body, "migration.X",
|c| …)` pattern byte-for-byte — claim, idempotent receipt, audit — same as
every sibling command:

| op | route | service fn | gate |
|---|---|---|---|
| `migration.backup` | `POST /api/v2/finance/commands/migration.backup` | `backup_operation` | `migration:operate` (`require_operator`) |
| `migration.preflight` | `POST /api/v2/finance/commands/migration.preflight` | `preflight_operation` (payload `operation_id`, `accept_review`) | operator |
| `migration.quiesce` | `POST /api/v2/finance/commands/migration.quiesce` | `quiesce_operation` | operator |
| `migration.rehearse_restore` | `POST /api/v2/finance/commands/migration.rehearse_restore` | `rehearse_operation` (payload `operation_id`, optional `set_id`) | operator |
| `migration.external_scan` | `POST /api/v2/finance/commands/migration.external_scan` | `external_scan_operation` | operator |
| `migration.approve` | `POST /api/v2/finance/commands/migration.approve` | `approve_operation` (payload `operation_id`, `approval_id`) | operator + bound approval |
| `migration.postcheck` | `POST /api/v2/finance/commands/migration.postcheck` | `postcheck_operation` | operator |
| `migration.status` | `POST /api/v2/finance/commands/migration.status` | `status_operation` | member-inspectable (no `require_operator` — service intent) |
| `migration.list_operations` | `GET /api/v2/finance/reads/migration/list_operations` (query `entity_id`) | `list_operations` | member-inspectable read |

`status` is read-shaped but mounted as a command (per the lane directive,
consistency beats purity: it returns an `Execution` receipt like every
`status_operation` sibling and POLICIES already carried it as a command row).
`list_operations` is a pure `Value`-returning read, so it rides `wire::read`
in the `reads/migration/*` family — a command mount would mint a fake write
receipt. All POLICIES rows pre-existed (`p(&[], false, &[])`); the operator
gate lives in the service (`require_operator` → `FORBIDDEN
operator_capability_required`) before any row lookup, so a member denial
needs no existing operation.

`migration.backfill.batch` stays `internal` — it is claimed off JobBook by
the MigrationBackfill worker lane, never an operator route.

## Gap 2 — `core.accounts.upsert` (canonical chart-of-accounts write)

Op name: `core.accounts.upsert` — `core` because the account master is the
GL read-model domain (`reads/core/accounts`), not a lane domain; `upsert`
covers insert-or-update by number exactly like the legacy
`accounting::service::upsert_account` it replaces (see
`finance/accounts/mod.rs` for the naming rationale — lane names like
`banking.account.open` are their own domain objects, not the CoA master).

* `POST /api/v2/finance/commands/core.accounts.upsert` →
  `finance/accounts/service.rs::upsert_account` inside `uow::execute` —
  envelope + claim + receipt + audit; never the `events` stream (the
  migrator's canonical-native rows; `backfill.rs` treats direct
  `chart_of_accounts` writes as canonical).
* Semantics ported 1:1 from `upsert_account` + `apply_account_upsert`:
  the same three denials in the same order (`account_type:unknown:<v>`,
  `account_number:empty`, `account_name:empty` — FORBIDDEN with
  `field:reason` since the 17-code vocabulary has no VALIDATION code);
  `account_number` trimmed; insert-or-update `ON CONFLICT (account_number)`
  with the projector's exact `COALESCE` update rule (omitted fields keep
  stored values, `is_active` defaults TRUE on insert); deterministic row id
  = the legacy lane's own SHA-256 `{tenant_id}:{number}` → RFC-4122 v5
  formula, so canonical rows collide with nothing the seeded lanes made.
* `current_balance` is never written — the column `DEFAULT 0.0000` supplies
  the new-row zero (identical to the projector's explicit write); the
  HC11-A freeze owns all balance writes.
* POLICIES: `p(&["journal:post"], false, &[])` — `journal:post` is the
  canonical capability `ledger:write` resolves to (`roles.rs`), the exact
  gate the retired v1 route enforced.

## Gap 3 — `core-worker` artifact

* `apps/core/Dockerfile`: builds `--bin core --bin core-worker`, copies
  both into the runtime image (`/usr/local/bin/core-worker` alongside
  `core`); the same image serves both entrypoints — no second build.
* `docker-compose.yml`: new `worker` service (between `core` and `web`)
  reusing the core build, `entrypoint: ["/usr/local/bin/core-worker"]`,
  `depends_on: [core]`, `FINANCE_WORKER_ID`/`FINANCE_WORKER_PRINCIPAL_ID`
  env added with comments covering the `WorkerSettings` knobs; env parity
  with the api service (`GLOBAL_CATALOG_*`, `TENANT_POOL_*`, `RUST_LOG`).
* `.github/workflows/rust-release.yml`: patch-file only (lane rule —
  workflow edits are never committed). See
  `docs/finance-os/hard-cutover/patches/hc10d-rust-release-worker-binary.patch`:
  build both bins, stage+sha256 both, upload both artifacts, publish both
  under `apps/core/bin/linux-amd64/` with the same diff checks.

## Gap 4 — ops.rs INVENTORY corrections

* `identity.create_organization` → `mounted_command`,
  `/api/v2/finance/identity/organizations` (meta.rs mount).
* `identity.provision_company` → `mounted_command`,
  `/api/v2/finance/identity/provision-company`.
* Added the 5 missing `banking.*` rows: `account.open`, `account.update`,
  `import.commit`, `import.parse`, `import.stage` as `mounted_command`
  with their `/api/v2/finance/commands/banking.*` routes.
* Added the 9 new `migration.*` command rows + `migration.list_operations`
  as `mounted_read`; `core.accounts.upsert` at the table head (domain
  `accounts` sorts before `assets`).
* `migration.backfill.batch` remains `internal` (worker-dispatched).

OPS count: 304 routed command ops (+24 internal names such as
`migration.backfill.batch`; `core.accounts.upsert` + the 8 new command
ops included; `migration.status` was already catalogued). INVENTORY:
331 rows. READS: 246.

*Corrected post-review — earlier draft over-counted; generated table
re-derived on the merged tip.*

## Executable evidence

`tests-container/tests/v2_operator_surface.rs` (new file, real
testcontainers PostgreSQL, mounted `v2_router()`):

* `member_gate_denies_mutating_ops_but_status_and_list_read` — a
  FINANCE_MANAGER member (ledger:read/write, workspace:read,
  invoice:approve; NO `migration:operate`) is FORBIDDEN
  `operator_capability_required` on all 12 mutating routes; `status` and
  `list_operations` return 200 for the same member; unauthenticated → 401.
* `operator_cutover_chain_through_public_routes` — the full cutover driven
  through `POST /commands/{op}` + `GET /reads/...` on the seeded legacy
  stream: open → backup → rehearse_restore → preflight(accept_review) →
  quiesce → expand → external_scan(CLEAN) → drained backfill →
  verify(PASS) → governed approve (workflow `any_member` quorum bound to
  `approve_intent_digest`) → activate → postcheck(PASS) → status +
  list_operations read back as ACTIVATED; `/capabilities` advertises every
  new mount.
* `core_accounts_upsert_insert_update_deny_and_replay` — insert returns
  the deterministic row id + zero DEFAULT balance; conflict-update applies
  COALESCE semantics (omitted `is_active` preserves stored FALSE);
  same-key+payload replays the receipt byte-stable (`replayed:true`, same
  `command_id`); same-key+changed-payload → 409 IDEMPOTENCY_CONFLICT;
  reader without `journal:post` → FORBIDDEN `capability:journal:post`;
  each ported validation denial asserted with its `field:reason`.

## Verify

```bash
cd apps/core
CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings
CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings
SKIP_DOCKER_TESTS=0 python3 ../../scripts/run-suite-counted.py \
  --min-executed 500 --max-ignored 0 --timeout-seconds 5400 -- \
  cargo test --locked --manifest-path tests-container/Cargo.toml
```

| command | result |
|---|---|
| `cargo clippy --all-targets -- -D warnings` | PASS — 0 errors/warnings (dsir future-incompat note only) |
| `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | PASS — 0 errors/warnings |
| `SKIP_DOCKER_TESTS=0 python3 ../../scripts/run-suite-counted.py --min-executed 500 --max-ignored 0 --timeout-seconds 5400 -- cargo test --locked --manifest-path tests-container/Cargo.toml` | PASS — `suites=71 executed=651 (passed=651 failed=0) ignored=0 rc=0 elapsed=869s` FINANCE-GATE-PASS |

New-file proof: `v2_operator_surface.rs` — 3 tests, all pass:
`member_gate_denies_mutating_ops_but_status_and_list_read`,
`operator_cutover_chain_through_public_routes`,
`core_accounts_upsert_insert_update_deny_and_replay`.

One out-of-lane-path fixup was required for CI: `apps/core/src/api/mod.rs`
carried a `cargo fmt --check` violation introduced by base commit
`a433534` (HC06 post-merge); the push CI gate runs crate-wide fmt so the
lane applied the one-block rustfmt reformat (4 lines, formatting only).
