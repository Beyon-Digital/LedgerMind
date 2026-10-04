# Capacity & metrics expectations

Normative basis: handoff §20 (performance/reliability limits, measurement
discipline), §19.3 (metrics distinguish queue delay / DB time / lock wait /
provider time / user-visible failure), §7.2 (worker bounds).

These are **design targets to measure against**, not production promises —
§20: gates are benchmark-backed; record measured values, never "guessed
fast enough."

## Operational limits (§20 proposed starting points — enforced by the substrate)

| Limit | Where it's bound in code | Value |
| --- | --- | --- |
| Interactive page size | read DTOs | default 50, hard cap 500; exports go through jobs, never unbounded JSON |
| Job claim batch | `jobs::types::MAX_CLAIM_BATCH` | 64 per pass |
| Lease duration | `jobs::types::MAX_LEASE_MS` | ≤ 15 min |
| Attempts | `jobs::types::MAX_ATTEMPTS_CAP` | ≤ 32; retry backoff 250 ms→60 s capped + deterministic jitter |
| Per-tenant live leases | `ClaimSpec.max_inflight` | caller-set cap — one tenant's burst can't starve the pool (§7.2) |
| Worker per-pass work | `ClaimSpec.limit` | bounded per run; loops are passes, not streams |
| Payload sizes | `MAX_JSON_BYTES` / `MAX_*_LEN` | 32 KiB result/input payloads; name/key/reason bounds |
| SSE channel | `copilot::conversations::fanout` capacity | 256 queued events/run; laggards resync from SQL replay |

## Capacity planning inputs

Track these per deployment — they drive pool sizing and `max_inflight`:

- **Tenants** on the pool (schema count) and their activity distribution —
  fairness bounds assume per-tenant caps, so size for the busiest tenant's
  in-flight work, not the average.
- **Queue depth** (`jobs` QUEUED, `outbox_deliveries` PENDING,
  `inbox_messages` RECEIVED, `external_effects` claimable) — depth × pass
  cadence × `limit` = drain ceiling. If depth grows faster than the
  ceiling, add instances (fencing makes this safe) or raise per-tenant
  bounds deliberately.
- **Lease pressure** — live LEASED rows vs `max_inflight`; saturation
  shows as claims returning empty while QUEUED rows exist.
- **Datasets** from §20: SME → 100k → 1m postings, 10k parties/documents,
  100k bank lines/import, long copilot histories. CI fixtures stay small;
  large profiles run as a separate reproducible job.

## What to measure (§20 — distinguish the causes)

| Signal | Distinguishes | Source |
| --- | --- | --- |
| route p50/p95/p99 | user-visible latency | HTTP middleware |
| SQL statement counts + rows/buffers | N+1 regressions | `db::observe` instrumentation on SeaORM |
| pool acquisition time | connection starvation | `DbRegistry` pools |
| lock waits / deadlocks | contention | `pg_stat_activity`, `pg_locks` |
| claim→work latency (QUEUED→LEASED→SUCCEEDED age) | queue delay vs handler time | `jobs` row timestamps |
| outbox lag | delivery health | `outbox_deliveries` PENDING age |
| job retries / dead-letters | failure rate | `jobs.attempts`, `dead_letters` |
| lease_lost tally | fencing churn / worker flapping | `RunReport.lease_lost` per pass |
| SSE reconnect/resync events | fanout health | SSE layer + `ai_run_events` replay |
| copilot first-event / tool / run latency + tokens | provider time | copilot run events |
| actual user-visible failures | the only denominator that matters | request outcomes |

No sensitive query values or prompts in metrics/logs (§19.2 — opaque
references, redaction).

## Alerting thresholds to set at deploy time

- `dead_letters` growth > 0 sustained — always actionable (each row
  carries `action_hints`; resolve through `dead::resolve_dead_letter`).
- QUEUED→LEASED p95 exceeding one pass cadence — worker starvation.
- LEASED-past-expiry count growing — reclaim works automatically; growth
  means reclaiming instances are down or `lease_ms` mis-sized.
- `lease_lost` rate elevated — two instances racing the same rows
  (expected occasionally) or a flapping worker.
- Pool acquisition p99 rising before request latency — early capacity
  signal.

## Reference numbers proven by the R01 suite

- Restore rehearsal digests `~90+` pool tables (tenant template at head)
  plus the catalog set row-for-row in seconds on `postgres:11-alpine`.
- Worker passes claim ≤ `limit` rows per pass and finalize each in its own
  transaction — per-pass DB work is `O(limit)`, never unbounded.
