# Perf Smoke — Task 9.2 (2026-08-26)

## Method

- Endpoint: `POST /graphql` — `getAccountBalances(tenantId)` over a seeded
  chart of accounts (50 rows), identical data shape for both stacks.
- Load: 200 requests, 8 concurrent threads, warmup run discarded; httpx
  client-side timing.
- Environment: same host (macOS x86_64), same PostgreSQL 16 container
  (`postgres:16-alpine`), same tenant schema/data layout.

| Stack | Notes | samples | errors | p50 ms | p95 ms | mean ms |
|---|---|---|---|---|---|---|
| `apps/api` (FastAPI/Strawberry, uvicorn) | reference implementation at HEAD | 200 | 0 | **563.37** | **2443.43** | 734.81 |
| `apps/core` (axum/async-graphql, `--release`) | unified Rust binary | 200 | 0 | **62.22** | **130.91** | **66.10** |

## Result

Core is ≈9× lower p50 and ≈19× lower p95 latency than the Python reference
under this smoke profile while serving byte-parity responses (SDL/golden
suites green).

Caveats: single-endpoint smoke; uvicorn defaults (1 worker); client-side
timing includes local loopback only. Numbers are directional evidence for the
cutover, not a benchmark of record.
