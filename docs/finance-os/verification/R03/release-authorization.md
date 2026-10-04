# R03 — Release Authorization Record

**Statement of scope (read first):** this record is the §22/§25 release-authorization artifact.
**Checking this gate authorizes NO deployment and NO production money movement.** It certifies
review-readiness of the merged code surface only; every operational activation below still requires
its named approval.

- Reviewed SHA: `78410acb63c1d2706ce2a342ce595e44b508a4f2` on `finance-os/integration`
- Contract: `finance-os-contracts/1.0.0` (locked)
- Reviewer: release-review lane (independent — implemented none of the code)
- Evidence: `evidence.md` (all §22.3 suites re-run green), `acceptance-matrix.md`,
  `security-ops-review.md`, `compatibility-matrix.md`

## A. Scope CLEARED for release

**Cleared: a scoped self-hosted / local backend release** of the integrated SHA under these
posture conditions:

| # | Condition | Basis |
|---|---|---|
| R-1 | Providers in sandbox posture only: `ScriptedSandboxConnector`; no live PSP dispatch | `live_dispatch_denied_absent_activation_approval` proof; no live connector ships |
| R-2 | `COPILOT_LM_PROVIDER=mock` (or operator's own Azure OpenAI config); core accounting functional without paid AI/SaaS | §19.4 posture; copilot fails closed without creds |
| R-3 | Deployments use liveness-only `/health` plus the documented operational substitute for readiness (R01 F-01) | `operations/drain-restart-health.md` |
| R-4 | Single-instance or self-hosted API+workers topology; SSE fanout is in-process (F-02) — multi-instance clients resync | `operations/deployment-runbook.md` |
| R-5 | Per-deployment backup/restore rehearsal executed before activation (procedure in `operations/backup-restore.md`; proof pattern in R01) | restore rehearsal evidence |
| R-6 | Extension machinery active with NO jurisdiction packs advertised (none ship); `TRUSTED_MODULES` is compile-time only | X05 |
| R-7 | A03 agent profiles usable only by SERVICE_PRINCIPAL principals; `mock` model → deterministic outputs | A03 evidence |
| R-8 | Simulation engine X04 remains internal — no transport surface | X04 isolation proofs |
| R-9 | Deployment PostgreSQL ≥ the tested `postgres:11-alpine` baseline; re-run `schema_diff` + smoke on target engine before cutover | evidence limitation 1 |

Under these conditions the merged surface — foundation perimeter, SME loop, operations,
enterprise wave, differentiators (X01–X03), copilot profiles, extension machinery — is
**release-ready**.

## B. Scope that REMAINS GATED (not cleared)

| Gated scope | Required to lift | Owner |
|---|---|---|
| Public / OSS release | license decision (`oss/license-decision.md` OPEN), SECURITY.md real contact, repo visibility + package publishing authorization | **owner** (§19.4 — cannot be done by a lane) |
| Live PSP money movement | activation approval (`payment:approve` bound approval + SoD) **and** a real provider connector **and** provider review | owner + provider |
| Statutory submission capabilities (`SUBMISSION_ADAPTER`, `OFFICIAL_SUBMISSION`) | provider + jurisdiction review per X05 gradation | owner + provider/jurisdiction |
| Jurisdiction packs / localization content | jurisdiction review; none shipped | owner |
| Managed multi-instance deployment | authenticated readiness endpoint (F-01) + SSE fanout or documented resync posture (F-02) | engineering + owner |
| `agent.*` profiles for human principals | profile review — currently SERVICE_PRINCIPAL-only by construction | owner |
| Live AI model providers | operator credentials + provider policy review (BYO supported) | operator |
| X04 simulation exposed to users | perimeter wiring task (none scheduled); stays internal | owner |

## C. Required reviews — status

| Review | Status | Record |
|---|---|---|
| Accounting review (profiles/treatments inventory) | COMPLETE | E08 `profile-inventory.md` + ACCEPT v2 |
| Security review | COMPLETE | P05 + gate authz evidence + this `security-ops-review.md` |
| Provider review (sandbox contracts) | COMPLETE for sandbox | K04 `provider_payments` 8/8 |
| Provider review (live dispatch) | NOT DONE — correctly deferred | gating for B above |
| License review (inventory + options) | COMPLETE | R02 inventory, decision record |
| License decision | OPEN — owner only | blocks public release |
| Ops/restore readiness | COMPLETE | R01 evidence + runbooks |
| Contract stability | COMPLETE | `contract-version.json` locked 1.0.0; goldens frozen |
| Compatibility | COMPLETE | `compatibility-matrix.md` — all green |

## D. Authorization statement

> The release-review lane certifies the integrated SHA `78410acb` as **ready for a scoped
> self-hosted/local backend release under conditions R-1…R-9**. All scopes in section B remain
> gated and require their named owner/provider/jurisdiction signoffs before activation.
>
> **This certification authorizes NO deployment, NO public release, and NO production money
> movement.** Deployment is an owner action; live money movement additionally requires the
> K04 activation-approval path which itself requires a provider review this program does not
> contain. Gate completion is not permission to send money or publish.
