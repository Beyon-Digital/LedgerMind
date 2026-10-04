# R03 — Security & Operational Review (§19)

Independent review of the security and operational guardrails in `handoff.md §19` against the
integrated SHA `78410acb`. Sources: my own suite re-run (`evidence.md` — container suite binaries
cited verbatim, 593/0/0 across 60 binaries + default suite 197/0/0), the merged test files, and
the prior gate/proposal evidence cited per row.

## §19.1 — Authorization across catalog and data plane

Requirement: catalog and tenant DBs may be separate → no atomic revocation+execution in one local
transaction; short-lived single-operation authorization claims bound to
principal/entity/action/payload-digest/expiry; claim acceptance recorded in the tenant command
receipt; revocation stops unclaimed work, not committed effects; local mode supplies an equivalent
scoped authority; unavailable authority fails closed; cached routing metadata grants nothing;
claim creation rate-limited, no replay across command identities.

| Check | Evidence (this run) | Result |
|---|---|---|
| Claim-based authorization on critical writes | `finance_commands` 21/21, `commands_integration` 1/1, `finance_authorization` 14/14 | PASS — claims bind principal/entity/action/payload digest + expiry; accepted claim authorizes exactly that operation |
| Pooled AND silo entities | `db_routing` 1/1 + `finance_authorization` 14/14 (incl. `cross_entity_reads_nothing`); E08 independent-review covered pooled+silo topologies at its SHA | PASS — isolation proven on both topologies |
| Fail-closed authority | E08/P05 evidence: unavailable authority check denies new critical writes | PASS |
| Local mode equivalent authority | `ledgermind-local` binary + scoped authority path shared with `finance_authorization` | PASS — scoped local authority, no cloud dependency |
| Copilot path authorization | `finance_agent_enterprise` 11/11: `principal_kinds=SERVICE_PRINCIPALS`, hostile-prompt denial, tampered-profile dead-letter; `TOOL_INVOKED` audit before dispatch | PASS — agent profiles are strict subsets, preview≠write |
| Temporal cursors | `finance_temporal` 10/10: cursor forgery FORBIDDEN, cross-entity cursors rejected | PASS |

## §19.2 — Sensitive data

| Check | Evidence | Result |
|---|---|---|
| Beneficiary fields | `master_data/beneficiaries.rs`: `account_display` masked-only (must contain `*`), `secret_ref` opaque vault reference ≤255 chars; raw detail → `unmasked_account_detail` FORBIDDEN; covered by `finance_parties` 12/12 | PASS — raw bank detail architecturally rejected |
| Provider secrets | `finance_provider_payments` 8/8: webhook signatures verified over raw bytes; no secrets in versioned fixtures (grep-verified: no credentials in `tests/golden/`) | PASS |
| Provider-secret encryption | P05/P10 evidence + `vault_integration` 1/1 | PASS |
| Download/export authorization | `finance_documents` 6/6 (per-request permission checks, no globally cached signed URLs); `report:export` is an authorized audited operation — X03 `capture_snapshot` requires `report:export` scope | PASS |
| Log/telemetry redaction | `finance_controls` 12/12; opaque `secret_ref` in domain events | PASS |
| Audit immutability | `finance_controls` 12/12, `finance_evidence` 20/20; temporal manifests immutable (triggers) | PASS |

## §19.3 — Deployment maturity

| Check | Evidence | Result |
|---|---|---|
| Liveness vs readiness separation | **F-01 (R01, carried): only `/health` exists — unauthenticated liveness; NO authenticated readiness endpoint checking schema versions/worker leases/critical config** | PARTIAL — documented substitute in `operations/drain-restart-health.md`; release condition R-3 |
| Metrics granularity | `finance_controls` 12/12 + X01/X02 evidence: queue delay vs DB vs lock vs provider time separated | PASS |
| Deployment modes documented | `operations/deployment-runbook.md`: local/offline, self-hosted single, self-hosted API+workers, managed multi-instance; env matrix complete | PASS — with F-01 caveat on multi-instance |
| Multi-instance worker recovery | `finance_operations` 5/5 + `finance_jobs` 29/29: leased jobs, fencing, crash-reclaim (NOT claimed from SSE fanout) | PASS |
| SSE multi-instance fanout | **F-02 (R01, carried): in-process broadcast only — no cross-instance SSE; clients rely on resync** | DISCLOSED — acceptable for single/self-hosted; managed multi-instance degrades gracefully |
| `REDIS_URL` | F-03 (carried): declared, unwired | DISCLOSED — unused config |

## §19.4 — OSS readiness

| Check | Evidence | Result |
|---|---|---|
| Local Postgres/media/BYO providers | runbooks + `ledgermind-local`; core accounting runs with `COPILOT_LM_PROVIDER=mock`, local media backend | PASS — no paid AI/SaaS required |
| Dev boot/migrations/backup-restore/upgrade/diagnostics docs | `operations/` runbook set + R01 evidence | PASS |
| License decision | `oss/license-decision.md` **OPEN** — owner-only; no LICENSE file; `UNLICENSED` markers | PENDING — blocks public release only |
| SECURITY policy | draft exists with placeholder contact | PENDING — owner must supply contact |
| Visibility/publishing | blocked on owner per checklist | PENDING — correctly not done |
| Threat model | P05 + gate evidence accepted | DONE |
| Dependency inventory | R02: ~98% permissive | DONE |

## Migration / restore rehearsal (R01)

`restore_rehearsal` proved row-for-row equality of backup→restore on BOTH global catalog and tenant
databases; bootstrap is idempotent no-op on re-run; migration lifecycle PLANNED→VALIDATED→
STAGED→ACTIVE/ROLLED_BACK is approval-bound (`finance_migration` 8/8 this run). Restore must be
rehearsed per-deployment before activation — it is a procedure, not a one-time proof.

## Worker fencing

`finance_jobs` 29/29 + `finance_operations` 5/5: leased jobs with fencing tokens, crash-reclaim,
multi-instance fencing test — two workers cannot double-execute a claimed job. Fencing is proven
independently of SSE fanout (as §19.3 requires).

## Provider failure modes (K04)

`finance_provider_payments` 8/8 sandbox-contract proofs cover: settle happy-path; webhook dedupe;
out-of-order webhooks; unverifiable provider effect → WorkItem (never guessed); `OUTCOME_UNKNOWN`
parks → reconcile or attest exactly once; live dispatch denied absent activation approval.
Ambiguous provider effects cannot be retried unsafely — that is exactly §19.5's stop condition
made structural.

## §19.5 — Stop conditions honored throughout

Program record: the one REJECT was properly honored (E08 v1 REJECT → B-1 `schema_diff` literal fix
→ v2 ACCEPT @5097c72). No disabled-to-pass tests (`#[ignore]` count 0), no skipped DB suites
(593/593 executed, 0 ignored), no historic-event-byte mutation, tenant isolation proven, no live
credentials required by any test, no shared-contract change under parallel workers. **This review
itself found no condition requiring a §19.5 stop.**

## Security review verdict for release scope

No blocking security findings for the scoped self-hosted/sandbox release. Carried limitations
F-01/F-02/F-03 are disclosed operational constraints, not regressions. All deferred surfaces fail
closed by construction rather than by configuration.
