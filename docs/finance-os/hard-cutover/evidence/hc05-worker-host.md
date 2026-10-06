# HC05 — Production and local finance worker host

Branch `finance-os-hard-cutover/hc05-worker-host` → base
`finance-os-hard-cutover/integration` (tip `3d79aea`).

Ships an explicit supervised worker process plus the in-lib host the
embedded local/desktop runtime spawns — one composition
(`jobs::standard_host`) serves both, so hosted fleets and local installs
can never drift on the dispatch table. All claiming/finalizing stays
inside the existing P08 lease machinery (`FOR UPDATE SKIP LOCKED` +
`lease_owner`/`fencing` triple + short commit-before-work txns); this
lane adds supervision, scoping, readiness, and the handler registries —
it does not re-implement claiming.

## The host — `src/finance/jobs/host.rs` (~1050 LOC, new)

`WorkerHost::builder(registry, HostConfig)` → `.jobs(JobBook)` /
`.inbox(InboxBook)` / `.outbox_channel(channel, adapter)` /
`.effect_connector(connector, adapter, max_ver)` /
`.disabled_connector(name)` / `.lane(PerEntityLane)` → `.build()` →
`run_pass()` | `run()` | `spawn() -> WorkerHandle{token, shutdown, join}`.

- `HostConfig { worker_id, principal, poll_ms, claim: ClaimSpec,
  heartbeat_ms, tenant_refresh_ms, tenant_allowlist, schema_epoch }` —
  `validate()` rejects empty ids / zero principal / out-of-bounds lease
  or heartbeat values before the first pass.
- `discover_scopes(registry, principal)` → `[EntityScope]` via
  `identity::entities_for_principal` (ACTIVE memberships × ACTIVE
  entities, sorted); `tenant_scopes` groups per tenant and applies the
  optional allowlist. Served-set refreshes on `tenant_refresh_ms`.
- `run_pass` = round-robin over `TenantScope`s. Per tenant: a
  rep-context `resolve_worker(principal, tenant, entities[0])` +
  `open_routing_target`, then inside tenant-routed transactions:
  `run_jobs_dispatch_once` → `process_inbox_dispatch_once` →
  `drain_outbox_once` per registered channel →
  `drive_effects_scoped_once` → per-entity `lane.drive` — then a
  throttled `record_beat` upsert. A failing lane lands in
  `TenantPass.lane_errors` and the pass continues; a failing tenant is
  skipped (`skipped` reason string), not fatal.
- Fresh authority per row: the dispatch loops mint a new
  `resolve_worker` per claimed row (entity/book/correlation from the
  row), so a rotated/revoked membership loses authority between claims —
  `auth_failure` maps `AuthorizationError` onto `Failure`
  (`RETRYABLE_CONFLICT`/`DEPENDENCY_UNAVAILABLE`/`VERSION_CONFLICT` →
  Retryable; everything else Permanent, reason
  `authority_unresolved:{reason}`).
- `stop: &AtomicBool` is checked between every claimed row and between
  lanes; the heartbeat flips to `DRAINING`, then `STOPPED` after the
  in-flight row finalizes.

### Readiness — heartbeat + schema epoch, not HTTP

`worker_heartbeats` (tenant-plane, additive DDL — see Migrations) upserts
`(worker_id, tenant_id) → {substrate_epoch, state, last_beat_at,
pass_count, diag}` through the same tenant-scoped route the claims use —
a beat therefore attests reachability AND substrate compatibility in one
write. `readiness(tx, expected_epoch, max_age_ms)` returns
`Readiness{ready, reason, schema, beats}` with reason ∈
`schema_incomplete` | `no_beats` | `stale_beats` | `not_running` |
`epoch_mismatch` | `ok`. `probe_schema` checks `to_regclass` for `jobs` +
`worker_heartbeats`. `WORKER_SCHEMA_EPOCH = 1` stamps every beat; a fleet
built against a newer substrate epoch reports `epoch_mismatch` rather
than silently serving a drifted contract.

## The dispatch layer — `src/finance/jobs/worker.rs` (extended)

- `JobBook` — `(handler, version) → Arc<dyn JobHandlerFactory>`;
  `book.handlers()` (sorted deduped names) is the claim allowlist.
  `JobHandlerFactory::for_ctx(&ResolvedExecutionContext)` —
  `StaticJob` (already-bound handler) and `CtxJob(F)` (bind per row)
  impls.
- `InboxBook` — name-keyed `InboxHandlerFactory` with the same
  `StaticInbox`/`CtxInbox` pair.
- `run_jobs_dispatch_once` / `process_inbox_dispatch_once` — claim with
  the book's allowlist (empty book claims *nothing*), per-row ctx,
  fenced finalize; a handler miss is a Permanent
  `handler_unregistered:{name}@{version}` → DEAD + dead-letter (never a
  silent skip).
- `EffectDispatcher` (impl `EffectAdapter`) — connector+version keyed;
  a miss produces Permanent `connector_unregistered:{c}`; a claim whose
  `contract_version` exceeds the adapter's max produces Permanent
  `contract_version_unsupported:{c}@{v}>{max}`.
  `DisabledEffectAdapter` produces Permanent `provider_disabled:{c}` —
  the operator kill-switch parks truthfully without calling out.
- `VersionedOutboxAdapter{inner, max_contract_version}` — same
  version-gate for deliveries.

## Allowlist claims — `queue.rs` / `effects.rs` (extended)

`queue::claim_for_handlers(tx, spec, handlers: &[String])` and
`effects::claim_for_connectors(tx, spec, connectors: &[String])` extend
the claim predicates with `handler = ANY($n)` / `connector = ANY($n)` —
the dispatcher claims only what it can execute, so rows for
self-claiming lanes (banking imports, migration backfill) or disabled
providers are never stolen and never need claim-then-park. The reclaim
branch (`state='LEASED' AND lease_expiry <= NOW()` → fencing+1) is
unchanged — that is the fencing proof below.

## The process — `src/bin/core_worker.rs` (`core-worker`)

Env-only config identical to `core` plus the additive
`config::WorkerSettings` block (`FINANCE_WORKER_*`: `WORKER_ID`,
`PRINCIPAL_ID`, `POLL_MS`, `CLAIM_LIMIT`, `LEASE_MS`, `MAX_INFLIGHT`,
`HEARTBEAT_MS`, `TENANT_REFRESH_MS`, `TENANT_ALLOWLIST`,
`DISABLED_CONNECTORS`, `READY_MAX_AGE_MS`) — fail-fast, no defaults for
identity. Modes:

| invocation | behavior |
|---|---|
| `core-worker` | supervised loop until SIGTERM/SIGINT → token flip → drain → STOPPED beats → `HostSummary` |
| `core-worker --once` | one `run_pass`, prints per-tenant counters — the local/desktop smoke + ops probe |
| `core-worker --check-readiness` | per-tenant `readiness` probe → one JSON line; exit 0 only when every served tenant is ready, 2 otherwise |

Fleet topology: N replicas share one `service_principals` row;
`worker_id` distinguishes claim identity; SKIP LOCKED + fencing makes
concurrent claims safe and makes a killed worker's lease reclaimable
(exactly-once proven below).

## The composition — `src/finance/jobs/compose.rs` (new)

`standard_host(registry, HostConfig, disabled_connectors)` binds every
supported accepted handler type:

- **Jobs**: enterprise `AUTOMATION_RUN` + `EVAL_RUN` lifted from
  `enterprise::register_handlers` into `StaticJob` factories (the eval
  model adapter binds `UnboundModelAdapter` — eval jobs park
  `eval_model_unbound` FEATURE_UNAVAILABLE until a provider-backed
  adapter lands); ctx-bound `revenue` BILLING_EXECUTE +
  RECOGNITION_EXECUTE and `projects` RECURRING_GENERATE via `CtxJob`.
- **Inbox**: `intercompany.v1` → `IcInbox`.
- **Outbox**: `intercompany` channel → `IcTransport` behind
  `VersionedOutboxAdapter{max:1}`; unregistered channels stay PENDING.
- **Effects**: nothing registered by default — unregistered connectors
  stay APPROVED; `disabled_connectors` park on demand.
- **Lanes**: `automations.due`, `revenue.schedule.scan`,
  `projects.recurring.scan`, `banking.import.process`,
  `migration.backfill.batch`.

## Migrations

`src/finance/jobs/migrations/tenant.sql` — appended `worker_heartbeats`
+ index only (strictly additive, `IF NOT EXISTS`). **Shared-surface
flag**: `migrations/tenant_template` `include_str!`s a *copy* of that
file at revision time, so the append does not reach provisioning —
`patches/hc05-tenant-template-worker-heartbeats.patch` adds revision
`m20261005_000152_create_worker_heartbeats` (byte-identical block;
verified `cargo check -p tenant-template-migration`).

## Shared-surface patches (controller-integrated)

- `patches/hc05-local-worker-wiring.patch` — `src/local/embedded.rs`:
  `local_worker_principal` (upsert LOCAL_USER_ID entity admin +
  find-or-register `local-worker` SP — durable across boots) bound at
  `boot()`; `run_server` spawns `jobs::standard_host` and, after the
  axum shutdown future resolves, `worker.shutdown()` → `join().await`
  BEFORE `runtime.shutdown()` (drain order: stop claims → finish
  in-flight → stop engine).
- `patches/hc05-tenant-template-worker-heartbeats.patch` — above.

**Readiness surface**: `core-worker --check-readiness` (exit code + JSON)
is the shipped finance-readiness probe; when the controller wants an
HTTP form, `jobs::host::readiness(tx, epoch, max_age)` inside any
tenant-routed request is the same check — recommend a `/readyz` in the
router wiring pass, not `/health` (which stays unauthenticated/liveness
only).

## Tests — `tests-container/tests/worker_host.rs` (new, 7 tests)

| test | proves | required_check |
|---|---|---|
| `worker_process_execution` | one row each on jobs/inbox/outbox/effects → `run_pass` → all terminal + zero dead-letters + readiness ok | `worker_process_execution` |
| `worker_fencing_recovery` | lease committed under "w-dead" → lease expired → successor claims and finishes the same row exactly once; stale-owner `queue::complete` rejected `VERSION_CONFLICT:lease_lost` | `worker_fencing_recovery` |
| `local_worker_lifecycle` | `spawn()` → RUNNING beat visible → readiness ok → `shutdown()` → `join` → STOPPED → readiness `not_running` — the same API `local::run_server` drives | `local_worker_lifecycle` |
| `graceful_shutdown_drains_inflight` | SIGTERM mid-job: entered row finalizes SUCCEEDED after shutdown flag, next row never claimed; lease reclaim + successor completes it | graceful drain invariant |
| `tenant_fair_scheduling` | two served tenants, one pass, both jobs SUCCEEDED + both ready | per-tenant bounds + fairness |
| `truthful_parking` | unknown `(handler,version)` → DEAD + `handler_unregistered:*` dead-letter; unregistered channel stays PENDING; unregistered connector stays APPROVED; `disabled_connector` → FAILED + `provider_disabled:*` dead-letter | truthful parking |
| `readiness_epoch_gate` | epoch-99 beats → `epoch_mismatch` at expected 1, `ready` at expected 99 | schema-compat readiness |

## Commands + counts

```bash
cd apps/core
CARGO_INCREMENTAL=0 cargo check --lib                                          # clean
CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings                  # clean
CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings   # clean
CARGO_INCREMENTAL=0 cargo test   # 200 passed / 0 failed / 0 ignored
CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml --test worker_host   # 7/7 pass
python3 ../../scripts/run-suite-counted.py --min-executed 500 --max-ignored 0 \
  --timeout-seconds 5400 -- cargo test --locked --manifest-path tests-container/Cargo.toml   # see log
```

Container-suite log: `hc05-container-suite.log`.

## Invariant map

- *Short claim txns + lease/heartbeat/fencing*: unchanged claim
  machinery; the host only chooses scope + allowlist. Fencing proof:
  `worker_fencing_recovery`.
- *No external calls while holding locks*: all adapter/handler calls
  happen after the claim tx commits; outbox/effect adapters run outside
  any lease tx.
- *Per-tenant bounds + fair scheduling*: `claim.limit`/`max_inflight`
  per pass per tenant; round-robin scope rotation; `tenant_allowlist`
  for hard partitioning.
- *Graceful shutdown*: `ShutdownToken` → finish in-flight row → STOPPED
  beat; SIGTERM path proven.
- *Tenant isolation*: every claim/finalize inside
  `db::routing::with_tenant_connection`; claims minted under the
  worker's service principal via `resolve_worker` — no user authority
  broadening.
- *Truthful parking*: unregistered/disabled/unsupported → DEAD/FAILED +
  dead-letter with diagnostic `reason_code` + `safe_detail.error_reason`
  + `action_hints`.
