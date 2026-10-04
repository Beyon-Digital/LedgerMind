# R03 — Legacy Client Compatibility Matrix

Verified on `78410acb` (contract `finance-os-contracts/1.0.0` locked). ADR-08: new REST surface is
additive; old clients preserved.

## Compatibility guarantee summary

| Client surface | Baseline behavior | On `78410acb` | Verdict |
|---|---|---|---|
| GraphQL schema (SDL) | frozen golden SDL | `golden_parity` 2/2 — SDL snapshot identical | COMPATIBLE |
| GraphQL request/response pairs | golden fixtures (incl. error codes/messages) | `graphql_golden_replay_parity` inside `golden_parity` 2/2 — byte-level replay | COMPATIBLE |
| GraphQL auth-failure semantics | errors inside GraphQL envelope, never HTTP 401 short-circuit | `finance_commands`/`finance_authorization` suites confirm guards raise UNAUTHENTICATED/FORBIDDEN | COMPATIBLE |
| `/ws/chat` frame transcript | golden frames | `golden_parity` covers chat frames | COMPATIBLE |
| `GET /health` | unauthenticated liveness body | golden health body identical | COMPATIBLE |
| `/api/v1/*` REST perimeter | scope-gated REST | route table byte-identical to baseline `3e031d4` — no route added, removed, or retyped | COMPATIBLE |
| Primary-book reads (reports, statements, journal) | legacy projection | `finance_sme_reports` 23, `reads_integration` 2, `finance_posting` 14 green; E02 keeps legacy primary-only | COMPATIBLE |
| Web app (`apps/web`) | vitest + lint | `vitest` 276/276 across 51 files; `turbo lint` exit 0 (`--max-warnings=0`) | COMPATIBLE |
| Mobile app (`apps/mobile`) | Expo SDK 57 | **0 diffs vs baseline** — untouched by program | COMPATIBLE (unchanged) |
| `packages/*` (ui, ui-native, config) | shared TS sources | **0 diffs vs baseline** | COMPATIBLE (unchanged) |
| `ledgermind-mcp` stdio | bin exists | modified (+45/−~20): exposes same scope-checked copilot registry — additive tool surface | COMPATIBLE |

## What legacy clients do NOT see (by design)

| New capability | Visibility to a v1 client |
|---|---|
| Multi-book secondary treatments (E02) | Invisible — projections stay primary-only; secondary books reachable only via new UoW/reporting paths |
| `sme.*` copilot tools (A02/A03) | 14 tool ids (`sme.cash_movement` … `sme.preview_correct_document`; Read/Preview only) under the existing `/api/v1/copilot/tools*` contract — additive |
| Temporal snapshots (X03) | No REST routes (`apps/core/src/api/` has no temporal module) — invoked internally via command UoW; `report:export`-gated |
| Treasury forecasts (X02) | No REST routes — same posture: internal invocation / copilot dispatch only; expected-balance separation enforced in engine |
| Extension/country packs (X05) | `/api/v1/tax/packs` + `/api/v1/tax/resolve` already existed at baseline; X05 added no routes — nothing advertised unless ACTIVATED + in-compat-range; no pack ships |
| Simulation (X04) | No transport wiring at all — not reachable |

## REST perimeter additive-ness

`apps/core/src/api/` has **zero diff vs baseline `3e031d4`** — the route table is byte-identical:
no `/api/v2/finance/*` routes were merged, and no v1 route was added, removed, or retyped. The
capability-maturity vocabulary is implemented (contract doc, P01) but its advertised `/api/v2`
endpoint is absent. Recorded identically by G02. Accepted limitation: new finance domains are
reachable via command UoW + copilot tool dispatch (previews) + internal worker passes through the
*existing* `/api/v1/copilot/tools*` routes — the new surface rides on the frozen contract, not
beside it. Verified by golden parity + zero-diff client trees.

## Golden parity status

- `tests/golden_parity.rs` 2/2 and `tests-container/tests/golden_replay.rs` 2/2 green on `78410acb`.
- Goldens NOT regenerated (forbidden); schema goldens under `tests/golden/schema_*.json` treated as
  immutable inputs — `schema_diff` 1/1 passes against them.
- One literal-alignment fix to `schema_diff.rs` was made under E08 (B-1) and independently verified
  as non-weakening (E08 v2 evidence).

## Verdict

**COMPATIBLE** — every legacy client surface is contract-identical or strictly additive; no v1
client-visible behavior regressed on the integrated SHA.
