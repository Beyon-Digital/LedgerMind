# R01 — Self-hosted/local operational and recovery readiness

**Owner:** operations lane (`devin/r01-operations`)
**Prerequisites:** G02 (SME gate — ACCEPTED)
**Exclusive resource:** operational-readiness
**Normative basis:** handoff §18 (migration/rollout), §19 (security/
operational guardrails), §20 (performance/reliability), §25 R01 acceptance.

## Scope delivered

Operational documentation + real container proofs. **Zero code changes** —
readiness gaps found while proving are recorded as findings below, not
implemented (lane rules).

### `docs/finance-os/operations/`

| Document | Covers |
| --- | --- |
| `backup-restore.md` | paired catalog+pool backup procedure, restore rehearsal steps, verification contract, retention checklist — anchored on §18.4 |
| `drain-restart-health.md` | health endpoint semantics, graceful drain/restart for API and workers, lease reclamation on restart, SSE-fanout-vs-durable-ownership — anchored on §7.2/§19.3 |
| `deployment-runbook.md` | four deployment modes, full env matrix, bootstrap order, per-tenant template application, P11 migration rehearsal procedure (approval-bound activate/rollback), upgrade order, do-not list |
| `capacity-metrics.md` | enforced operational bounds (`MAX_*` constants, page caps, lease caps), capacity planning inputs, §20 metric taxonomy with alert thresholds |
| `security-rotation.md` | full secret inventory + per-secret rotation procedures + post-rotation verification — anchored on §19.2/§19.3 |

### `apps/core/tests-container/tests/finance_operations.rs` — 5 tests

| Test | Proves |
| --- | --- |
| `restore_rehearsal_recovers_every_table_and_the_tenant_stays_usable` | Full rehearsal on two `postgres:11-alpine` containers: seed (committed journal + queued job + staged outbox event + catalog identity) → in-container `pg_dump --format=custom` of **both** databases → `pg_restore --exit-on-error` into a clean container → row-for-row digest equality on every base table → restored tenant resolves, idempotent posting replays byte-for-byte, fresh journal commits, restored queue drains |
| `multi_instance_workers_never_share_a_lease_and_stale_fencing_is_rejected` | Two independent `DbRegistry` instances race a shared queue: disjoint claims summing to every job, zero lease losses, one shot each at finalize; live lease invisible to the second claimant; expired lease reclaimed with `fencing+1`; stale owner rejected `VERSION_CONFLICT / lease_lost` on complete + heartbeat |
| `restarted_worker_reclaims_the_dead_lease_and_runs_it_once` | Crash remnant (lease_ms=0, fencing n) reclaimed by a different instance which runs it exactly once; the dead owner's heartbeat is `lease_lost` |
| `bookkeeping_runs_with_mock_provider_and_no_paid_ai_credentials` | `COPILOT_LM_PROVIDER=mock` with every `AZURE_OPENAI_*` var removed: `load_lm_settings` resolves empty params, `build_lm` succeeds, real `post_journal` commits + replays; negative case proves `azure_openai` fails closed naming `AZURE_OPENAI_ENDPOINT` |
| `bootstrap_rerun_is_a_noop_and_health_reports_liveness_only` | Second `bootstrap` reports `success && !created`; `GET /health` returns 200 `{"status":"ok"}` — documents the liveness-only semantics behind finding F-01 |

## Findings (readiness gaps — recorded, NOT fixed per lane rules)

| # | Gap | Where verified | Recommended lane |
| --- | --- | --- | --- |
| F-01 | No authenticated readiness endpoint; `GET /health` is liveness-only. §19.3 requires readiness covering DB schema versions, worker leases, and critical config without DSN exposure. | `src/rest/health.rs` (only `{"status":"ok"}`), grep for readiness across `src/` | controller follow-up (new route + readiness service) |
| F-02 | Copilot live-event fanout is an **in-process** `broadcast` channel; multi-instance deployments lose live events until SSE resync. The code comment itself names the seam (Redis Streams transport). Durable correctness is already guaranteed via `ai_run_events` replay. | `src/copilot/conversations/fanout.rs` | copilot/realtime lane |
| F-03 | Chat hub declares `REDIS_URL` + `chat:bridge:{tenant}`/`chat:dm:{a}:{b}` topic conventions and persist-before-publish, but no Redis subscriber/publisher loop exists in `src/` — cross-instance chat transport declared, wiring pending. | `src/realtime/hub.rs`, grep for redis usage in `src/` | realtime lane |

## Controller registrations needed

None. No shared-path edits: docs + tests only, no new module exports, no
migration registration, no env changes. `finance_operations.rs` is a new
test binary — cargo discovers `tests/*.rs` automatically; no
`[[test]]`/`Cargo.toml` entry required.

## Exclusive resource

`operational-readiness` — no other lane may touch
`docs/finance-os/operations/*` or `finance_operations*`.
