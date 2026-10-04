# Drain, restart & health — API + workers

Normative basis: handoff §7.2 (worker drain/crash recovery), §19.3
(liveness vs readiness, deployment modes), §20 (bounded execution).

## Process inventory

The deployment runs one binary, `apps/core` (`core`), serving on
`0.0.0.0:8000` (or `LEDGERMIND_LOCAL_PORT`/`8480` in local mode):

- **HTTP/WS surface** — REST `/api/v1/*`, GraphQL `/graphql`, `/ws/chat`,
  copilot SSE streams, `/health`.
- **Worker loops** — job/outbox/effect/inbox drain passes
  (`jobs::worker::{run_jobs_once, drain_outbox_once, drive_effects_once,
  process_inbox_once}`) invoked on a cadence within the deployment's worker
  scheduler. Each pass is bounded (`ClaimSpec.limit ≤ 64`,
  `lease_ms ≤ 15 min`, per-tenant `max_inflight` cap).

There is no separate worker binary today — a "worker process" is a
deployment instance running drain passes against its own `DbRegistry`
connection pool. That is exactly what the multi-instance fencing proofs
model: two independent `DbRegistry` instances = two worker processes.

## Health endpoints — what exists and what it means

| Endpoint | Auth | Returns | Semantics |
| --- | --- | --- | --- |
| `GET /health` | none | `{"status":"ok"}` | **Liveness only.** The process is up and answering. It does not check the databases, schema versions, or worker availability. |
| readiness | — | — | **Does not exist.** §19.3 requires an authenticated readiness check (DB schema versions, worker leases, critical config, no DSN exposure). Recorded as R01 finding F-01 — orchestrators must not treat `/health` as readiness. |

`CORE_DEV_AUTH=1` without `AUTH_SERVICE_ISSUER_URL` also mounts
`POST /dev/token` (a real JWT mint for local/e2e use) — never expose it in
production; the runbook's env matrix flags it dev-only.

### Probes (until readiness lands)

- **liveness probe** → `GET /health` (expect 200 + `{"status":"ok"}`).
- **readiness substitute for orchestration** → an authenticated check that
  validates the deployment's real requirements: catalog + pool connections
  open, `seaql_migrations` at head in `global_catalog` and each active
  tenant schema, and at least one recent worker pass for the enabled
  handlers. Do not run this unauthenticated — it must never expose DSNs
  (§19.3).

## Graceful shutdown semantics (verified in `src/main.rs`)

- `with_graceful_shutdown` is bound to Ctrl-C / SIGTERM: the listener stops
  accepting and in-flight requests complete.
- **`DbRegistry::dispose_all`** closes pools on shutdown.
- Bootstrap is idempotent: restarting re-runs catalog migrations (no-op at
  head), re-looks-up the seed tenant row (no re-create), and re-applies the
  tenant template (no-op at head). Proven:
  `bootstrap_rerun_is_a_noop_and_health_reports_liveness_only`.

## Drain procedure — API

1. Remove the instance from the load balancer / stop sending it new
   requests.
2. Send SIGTERM. In-flight HTTP requests and SSE streams finish against
   the existing process. SSE clients replay from `ai_run_events` on
   reconnect — durable truth is SQL, not the socket.
3. Confirm exit and remove from rotation.

## Drain procedure — workers

Worker drain is **lease-semantics drain**, not in-flight interruption:

1. Stop scheduling new `*_once` passes on the instance (stop the worker
   loop). This is the actual "drain" — there is no long-lived claim thread
   to kill safely mid-work.
2. Anything the instance already claimed stays LEASED under its
   `lease_owner` + `fencing` token until `lease_expiry`.
3. Either wait out `lease_expiry` (bounded by `lease_ms`) or let the next
   instance reclaim immediately once the lease lapses — recovery is
   automatic, not a runbook step.

**Why this is safe (proven, not asserted):**
`finance_operations.rs` —
`multi_instance_workers_never_share_a_lease_and_stale_fencing_is_rejected`
and `restarted_worker_reclaims_the_dead_lease_and_runs_it_once` prove on
real Postgres:

- a live lease is invisible to a second instance's claim (`SKIP LOCKED`
  claim tx),
- a lapsed lease is reclaimed with `fencing = old + 1`,
- the stale owner's `complete`/`heartbeat` are rejected
  `VERSION_CONFLICT / lease_lost:jobs:*` — a dead worker cannot flip a row
  it no longer owns,
- the reclaiming instance runs the job exactly once to `SUCCEEDED`.

## Restart procedure

1. Deploy the new binary/config.
2. Start: `Settings::from_env()` fails fast naming the first missing
   variable (per `load_db_target` order HOST→PORT→DB→USER→PASSWORD on both
   `GLOBAL_CATALOG_*` and `TENANT_POOL_*`). `copilot::lm::
   bind_from_env_lenient` is deliberately non-fatal — an invalid copilot
   config degrades copilot, never boot-blocking bookkeeping (§19.4).
3. Bootstrap applies idempotent catalog migrations + seed template.
4. Add back to rotation only after the readiness substitute passes.

Restart never loses queued work: job/outbox/inbox/effect rows are durable
Postgres state — a restart is a new claimant, not a reset.
`tokio::spawn`-local tasks are NOT durable work; the durable ownership
record is the row's lease triple (§7.2).

## SSE fanout vs durable ownership — read this twice

- **Copilot run events** fan out over an **in-process** `broadcast`
  channel (`copilot::conversations::fanout`, capacity 256). Multi-instance
  deployments do **not** share this bus: a client subscribed to instance B
  sees instance A's live events only after resync/reconnect — correctness
  comes from the `ai_run_events` SQL replay contract (instance-agnostic),
  latency degrades. The code itself marks the seam: *"Multi-instance
  deployments should swap `Fanout` for a Redis Streams transport."*
  Recorded as R01 finding F-02.
- **Chat hub** declares `REDIS_URL` + `chat:bridge:{tenant}` /
  `chat:dm:{a}:{b}` topic conventions for cross-instance fan-out
  (persist-before-publish). The Redis subscriber/publisher loop is not
  present in `src/` — transport declared, wiring pending. R01 finding F-03.
- **Neither fanout is ownership.** §19.3: multi-instance SSE fanout never
  proves safe multi-instance worker recovery. Ownership is the leased row
  + fencing token, proven above — that is why the fencing proofs exist as
  tests instead of prose.

## Quick reference — signals to alert on (§20)

| Signal | Source | Action |
| --- | --- | --- |
| `jobs` rows LEASED past `lease_expiry` | tenant schema | normal reclaim; alert only if count grows — reclaiming instance may be down |
| `jobs`/`deliveries`/`inbox`/`effects` DEAD or `dead_letters` rows | tenant schema | resolve via `dead::list_open`/`resolve_dead_letter`; each has `action_hints` |
| claim latency (QUEUED→LEASED age) | tenant schema | worker starvation or `max_inflight` saturation |
| outbox lag (PENDING deliveries) | tenant schema | adapter/transport down; check `drain_outbox_once` pass health |
