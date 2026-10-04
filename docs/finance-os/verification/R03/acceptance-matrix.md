# R03 — Release Acceptance Matrix

Capability × profile × provider acceptance matrix for the integrated release under review
(`78410acb`, contract `finance-os-contracts/1.0.0`).

**Vocabulary** (locked in `docs/finance-os/contracts/v1/capability-maturity.md`, P01):
`unavailable` → not implemented, never advertised, `FEATURE_UNAVAILABLE` ·
`scaffold` → exists, not accepted, never advertised ·
`sandbox` → deterministic fakes only, no live effects ·
`accepted` → passed task acceptance + gate evidence ·
`activated` → explicitly enabled for a deployment after provider/profile/license/security review.

**Release states used below:**

- **ACTIVATED-WITH-EVIDENCE** — merged, tested on the integrated SHA, cleared for the scoped
  self-hosted/sandbox release this gate certifies. "Activated" here means the capability is
  *releasable in the certified scope* — see `release-authorization.md` for what that scope is.
- **EXPLICITLY-DISABLED** — the mechanism exists but the shipped default is OFF/denied;
  enabling requires the named approval/review. Disclosure is mandatory: nothing is implicitly live.
- **UNAVAILABLE-PENDING-REVIEW** — deferred/never-implemented; must not be advertised.

Nothing outside a row below is live. Capabilities not listed are, by rule, `unavailable`.
Suite counts cited are this gate's own re-run on `78410acb` (see `evidence.md` — default suite
197/0/0; container suite 593/0/0 across 60 binaries).

---

## 1. Foundation perimeter (P00–P12; gate P12 ACCEPT @466b5ec)

| Capability | State | Evidence | Release condition |
|---|---|---|---|
| GraphQL perimeter (frozen) | ACTIVATED-WITH-EVIDENCE | `golden_parity` 2/2 on this SHA (`sdl_matches_golden` + `graphql_golden_replay_parity`) | Contract stays frozen for existing clients |
| REST perimeter `/api/v1/*` | ACTIVATED-WITH-EVIDENCE | route table byte-identical to baseline `3e031d4`; `finance_commands` 21/21, `finance_authorization` 14/14, `commands_integration` 1/1 | Scope-gated `ledger:read|write`, `tax:read|write`, `media:read|write`, `copilot:write` |
| `/api/v2/finance/*` REST routes | UNAVAILABLE-PENDING-REVIEW | not in `api/mod.rs`; G02 recorded same | Capability-maturity vocabulary implemented (`capability-maturity.md`); no v2 routes merged — accepted limitation |
| Command Gate / command UoW (copilot→ledger) | ACTIVATED-WITH-EVIDENCE | `finance_commands` 21/21, `finance_context` 7/7 — audit-before-forward, claim-bound | Copilot remains advisory-only |
| Document vault + media | ACTIVATED-WITH-EVIDENCE | `vault_integration` 1/1, `finance_documents` 6/6, `finance_delivery` 11/11 | `media:read|write` scopes; `MEDIA_STORAGE_BACKEND` env |
| Realtime `/ws/chat` | ACTIVATED-WITH-EVIDENCE | golden replay inside `golden_parity` | single-instance SSE fanout — F-02 |
| `/health` liveness | ACTIVATED-WITH-EVIDENCE | golden health body | liveness only — **F-01**: no authenticated readiness endpoint merged |
| Race/replay/fault harnesses (P02) | ACTIVATED-WITH-EVIDENCE | `finance_harness_faults` 3, `finance_harness_fixtures` 3, `finance_harness_gate` 2, `finance_harness_race` 3, `finance_harness_replay` 2 | test-side harness; supports determinism claims |

## 2. SME wave (C01–C08, K01–K04, A01–A02; gate G02 ACCEPT @0aa79ad)

| Capability | State | Evidence | Release condition |
|---|---|---|---|
| Parties/contacts/catalog/terms + beneficiary revisions (C01) | ACTIVATED-WITH-EVIDENCE | `contacts_integration` 1, `finance_parties` 12 | masked account + opaque `secret_ref` enforced |
| Document calculator + immutable issue kernel (C02) | ACTIVATED-WITH-EVIDENCE | `finance_documents` 6, `finance_posting` 14; document-math lib tests | — |
| AR open-item lifecycle (C03) | ACTIVATED-WITH-EVIDENCE | `finance_receivables` 18 | — |
| AP bill approval lifecycle (C04) | ACTIVATED-WITH-EVIDENCE | `finance_payables` 17 | bank-detail move → `APPROVAL_STALE` |
| Payment intents + locked allocation (C05) | ACTIVATED-WITH-EVIDENCE | `finance_settlements` 13, `finance_payables`/`finance_receivables` | allocation locked post-commit |
| Credits/refunds/corrections/reversal (C06) | ACTIVATED-WITH-EVIDENCE | `finance_corrections` 14 | reversal-only, no history rewrite |
| Render + reliable email delivery (C07) | ACTIVATED-WITH-EVIDENCE | `finance_delivery` 11, `finance_documents` 6 | delivery via outbox pattern |
| Aging/statements/subledger-GL tie-out (C08) | ACTIVATED-WITH-EVIDENCE | `finance_sme_reports` 23 | — |
| Bank feeds + deduped imports (K01) | ACTIVATED-WITH-EVIDENCE | `finance_bank_import` 14 | staged parsers; feed connectors deterministic |
| Bounded reconciliation engine (K02) | ACTIVATED-WITH-EVIDENCE | `finance_reconciliation` 11 | — |
| Reconciliation commit/sessions (K03) | ACTIVATED-WITH-EVIDENCE | `finance_reconciliation` 11, `finance_schedules` 8 | non-duplicating adjustments |
| PSP orchestration (K04) — **sandbox** | ACTIVATED-WITH-EVIDENCE | `finance_provider_payments` 8: settle, webhook dedupe/out-of-order, unverifiable→WorkItem, OUTCOME_UNKNOWN park→reconcile/attest-once | `ScriptedSandboxConnector` only |
| PSP orchestration — **live dispatch** | EXPLICITLY-DISABLED | `live_dispatch_denied_absent_activation_approval` proof: live send requires `payment:approve` bound approval + SoD | No real PSP connector ships; live money movement requires activation approval + provider review (owner) |
| Document ingestion + OCR | ACTIVATED-WITH-EVIDENCE | `finance_documents`, `finance_agent_grounding` 14 | OCR preview/assist; route 503s without models (`OCR_MODELS_UNAVAILABLE`) |
| Copilot A01/A02: chat, suggestions, automations, action previews, evals | ACTIVATED-WITH-EVIDENCE | `copilot_integration` 3, `copilot_runs` 27, `copilot_evals` 1, `finance_agent_sme` 8, `finance_agent_sme_evals` 1 | `COPILOT_LM_PROVIDER=mock` default |
| `O-1` known gap | DISCLOSED | O06 decision: `procurement.mark_paid` ↔ `payment_records` mirror unwired | PO paid-counters can drift from payment records; reconciled via reports, not mirrored state |

## 3. Operations (O01–O05; gate O06 ACCEPT @525266e)

| Capability | State | Evidence | Release condition |
|---|---|---|---|
| Employee expense approval + reimbursement (O01) | ACTIVATED-WITH-EVIDENCE | `finance_expenses` 8 | — |
| Procurement commitments + partial receipts (O02) | ACTIVATED-WITH-EVIDENCE | `finance_procurement` 26, `finance_procure_to_pay` 14 | — |
| Inventory quantities + weighted-average cost (O03) | ACTIVATED-WITH-EVIDENCE | `finance_inventory` 15 | — |
| Two/three-way matching (O04) | ACTIVATED-WITH-EVIDENCE | `finance_procure_to_pay` 14, `finance_procurement` 26 (`golden_path_commitment_chain`) | — |
| Projects/budgets/recurring schedules (O05) | ACTIVATED-WITH-EVIDENCE | `finance_projects` 13, `finance_schedules` 8 | — |
| Audit trail + controls | ACTIVATED-WITH-EVIDENCE | `finance_controls` 12, `finance_evidence` 20 | — |
| Migration lifecycle (PLANNED→…→ACTIVE/ROLLED_BACK) | ACTIVATED-WITH-EVIDENCE | `finance_migration` 8 | activation is approval-bound |
| Worker pool + job fencing | ACTIVATED-WITH-EVIDENCE | `finance_jobs` 29, `finance_operations` 5 (crash reclaim, multi-instance fencing) | R01 evidence |
| Backup/restore rehearsal | ACTIVATED-WITH-EVIDENCE | R01 `restore_rehearsal`: row-for-row equality on BOTH catalog and tenant DBs | runbook procedure exists; must be rehearsed per deployment before activation |
| Org/entity identity + provisioning (P03) | ACTIVATED-WITH-EVIDENCE | `finance_identity` 5, `finance_identity_provisioning` 7 | — |
| `ledgermind-local` embedded mode | ACTIVATED-WITH-EVIDENCE | bin builds; scoped local authority proven via `finance_authorization` + P05 claims | loopback-bound, local-signing secret; not a production topology |
| `ledgermind-mcp` stdio server | ACTIVATED-WITH-EVIDENCE | exposes copilot tool registry w/ same scope checks | inherits copilot tool posture (§6) |

## 4. Enterprise wave (E01–E07; gate E08 v2 ACCEPT @5097c72)

| Capability | State | Evidence | Release condition |
|---|---|---|---|
| FX settlement + stored rates + revaluation (E01) | ACTIVATED-WITH-EVIDENCE | `finance_fx` 8 | pinned bound rates only (no live rate feeds) |
| Multi-book treatments (E02): MIRROR / REMAP / ADJUST | ACTIVATED-WITH-EVIDENCE | `finance_multibook` 13 | one ACTIVE versioned map per entity+source_kind; legacy clients stay primary-only |
| Secondary-only adjustments isolation | ACTIVATED-WITH-EVIDENCE | `finance_multibook` 13 | adjustments never bleed into primary |
| Entity onboarding — DECLARED_OPENING init | ACTIVATED-WITH-EVIDENCE | `finance_identity_provisioning` 7, opening proofs in posting suites | only init path; bound approval required |
| Multi-tenant pooled+silo routing | ACTIVATED-WITH-EVIDENCE | `db_routing` 1 + lib routing tests (127 lib incl. routing unit tests) | transaction-local `search_path` behind SQL-safe identifier gate |
| Posting pipeline + period gate | ACTIVATED-WITH-EVIDENCE | `finance_posting` 14, `finance_close` 13 | — |
| Compliance controls + SoD | ACTIVATED-WITH-EVIDENCE | `finance_controls` 12, `finance_authorization` 14 | — |
| Contracts + revenue recognition (E04) | ACTIVATED-WITH-EVIDENCE | `finance_revenue` 14 | profiles in §5 |
| Intercompany saga + counterpart recon (E05) | ACTIVATED-WITH-EVIDENCE | `finance_intercompany` 10 | — |
| Consolidation runs/manifests/elims (E06) | ACTIVATED-WITH-EVIDENCE | `finance_consolidation` 8 | reviewed rules only |
| Close/reopen orchestration (E07) | ACTIVATED-WITH-EVIDENCE | `finance_close` 13, `finance_workflow` 11 | source-versioned |
| Minority consolidation | UNAVAILABLE-PENDING-REVIEW | E08 inventory: not implemented | — |
| Equity translation w/o pinned bound rate | EXPLICITLY-DISABLED | E08 inventory | only via pinned bound rates |

## 5. Accounting profiles (E08 profile inventory — release-graded)

| Profile | State | Evidence | Notes |
|---|---|---|---|
| Primary book projection | ACTIVATED-WITH-EVIDENCE | journal/ledger suites | the only book legacy clients see |
| Book treatments MIRROR/REMAP/ADJUST | ACTIVATED-WITH-EVIDENCE | §4 above | versioned maps |
| Lease `OPERATING_STRAIGHTLINE` | ACTIVATED-WITH-EVIDENCE | `finance_schedules` 8/8 (LeaseProfileSpec / LeaseProfileEnableSpec proofs) + E03 lane evidence (E08 accepted) | enabled-after-review per E08 |
| Lease `IFRS16_FINANCE` | EXPLICITLY-DISABLED | `finance_schedules.rs:1150` asserts `adapter_not_implemented`; `assets/handlers.rs` rejects enable for unimplemented adapters | activation request fails closed — cannot be approved into existence |
| Recognition `STRAIGHT_LINE_MONTHLY` | ACTIVATED-WITH-EVIDENCE | `finance_revenue` 14 + E08 inventory | — |
| Other recognition profiles | UNAVAILABLE-PENDING-REVIEW | `FEATURE_UNAVAILABLE` | deferred |
| Depreciation `DECLINING_BALANCE` | UNAVAILABLE-PENDING-REVIEW | E08 inventory | deferred |
| Unreviewed elimination rules | EXPLICITLY-DISABLED | E08 inventory; `finance_consolidation` proves rule review gate | blocked until review |

## 6. Copilot profiles & providers (A01–A03)

| Capability | State | Evidence | Release condition |
|---|---|---|---|
| Agent profile `agent.ap_specialist` | ACTIVATED-WITH-EVIDENCE | `finance_agent_enterprise` 11/11; `profiles.rs`: payables reads + payment-prep previews, `EffectClass::Preview` ceiling | service principals only |
| Agent profile `agent.ar_specialist` | ACTIVATED-WITH-EVIDENCE | same; receivables reads + receipt/correction previews, Preview ceiling | service principals only |
| Agent profile `agent.close_assistant` | ACTIVATED-WITH-EVIDENCE | same; all reads + recon match previews, Preview ceiling | service principals only |
| Agent profile `agent.controller_reviewer` | ACTIVATED-WITH-EVIDENCE | same; all reads, `EffectClass::Read`, READ_MODES, no act mode | service principals only |
| Strict-subset profile validation | ACTIVATED-WITH-EVIDENCE | `finance_agent_enterprise` 11: subset validation, hostile-prompt denial, tampered-profile dead-letter | — |
| `sme.*` tool dispatch via `/api/v1/copilot/tools/invoke` | ACTIVATED-WITH-EVIDENCE | `copilot/tools.rs:1042`; 14 tool ids (`sme.cash_movement`…`sme.preview_correct_document`); Read→MODE_ANALYZE, Preview→MODE_ACT | previews are artifacts — never ledger writes |
| Legacy automation imports | EXPLICITLY-DISABLED | A03 evidence: DISABLED unless safely mapped; UNMAPPED rejected | — |
| Copilot live model provider (`azure_openai`) | EXPLICITLY-DISABLED | config default `mock`; azure path fails closed without all four `AZURE_OPENAI_*` vars | operator credential config; not a code gate |
| Eval harness | ACTIVATED-WITH-EVIDENCE | `copilot_evals` 1, `finance_agent_sme_evals` 1 — synthetic-only + cost caps | evals never run against production data |

## 7. Extensions & country packs (X05)

| Capability | State | Evidence | Release condition |
|---|---|---|---|
| Extension kinds | ACTIVATED-WITH-EVIDENCE | `finance_extensions` 19/19: only `TrustedModule` + `CountryPack` — no code/SQL/third-party variants expressible | — |
| `TRUSTED_MODULES` compile-time allowlist (`tax.pack`, `finance.integrations.payments`) | ACTIVATED-WITH-EVIDENCE | `manifest.rs:23`; manifest describes existing compiled entry only | — |
| Country-pack data rows | EXPLICITLY-DISABLED | X05: data-only, effective-dated, reviewer metadata; **no real jurisdiction pack content ships** | nothing advertised unless ACTIVATED + in-compat range; test fixtures are synthetic |
| `CALCULATION_SUPPORT` / `RETURN_PREPARATION` capabilities | ACTIVATED-WITH-EVIDENCE | X05 gradation, `finance_extensions` 19 | within manifest-declared compat ranges |
| `SUBMISSION_ADAPTER` / `OFFICIAL_SUBMISSION` | EXPLICITLY-DISABLED | X05: submission-class activates PRODUCTION **only after provider+jurisdiction review**; `is_submission_class()` enforced at `activation.rs:148` | statutory submission requires named review + activation approval |
| Activation append-only ledger | ACTIVATED-WITH-EVIDENCE | X05: append-only, compat-range double-enforcement, no code storage in registry | — |

## 8. Differentiators X01–X04

| Capability | State | Evidence | Release condition |
|---|---|---|---|
| X01 deterministic controls + observability | ACTIVATED-WITH-EVIDENCE | `finance_controls` 12, `finance_evidence` 20 | — |
| Treasury forecasts (X02): DETERMINISTIC_13W | ACTIVATED-WITH-EVIDENCE | `finance_treasury` 16 | confirmed/scheduled/expected split; **expected never = available**; stale disclosures enforced |
| Treasury FX / unconverted exposures | ACTIVATED-WITH-EVIDENCE | `finance_treasury` 16: pinned rates; unconverted disclosed | no live rate feeds |
| Treasury scenario evaluations | ACTIVATED-WITH-EVIDENCE | labeled `UNCERTAINTY_ESTIMATE_NOT_A_GUARANTEE`, `calibrated=false` enforced | labels non-removable |
| `suggestions.apply` (treasury) | EXPLICITLY-DISABLED | X02: apply routes ONLY through C05 intent + bound approval | no direct apply path |
| Temporal snapshots (X03) | ACTIVATED-WITH-EVIDENCE | `finance_temporal` 10 | two-clock reads; immutable manifests; `audit:read`/`report:export`-gated; `UNKNOWN`/`PARTIAL_HISTORY` honest; cursor forgery FORBIDDEN |
| Simulation (X04) | EXPLICITLY-DISABLED (experiment-scoped) | `finance_simulation` 12: type-level isolation, hostile writes rejected, PARKED resource limits, proposals-only promotion, append-only | merged as isolated engine — **no transport wiring**; not client-reachable; sim writes land only in sim tables |

## 9. Governance (R01/R02)

| Item | State | Evidence | Release condition |
|---|---|---|---|
| Restore rehearsal procedure + proof | ACTIVATED-WITH-EVIDENCE | R01 evidence (row-for-row both DBs) | per-deployment rehearsal before activation |
| Runbooks: deployment, backup-restore, drain-restart-health, security-rotation, capacity | ACTIVATED-WITH-EVIDENCE | `docs/finance-os/operations/` | — |
| Dependency/license **inventory** | ACTIVATED-WITH-EVIDENCE | R02: ~98% permissive deps, UNLICENSED markers applied | — |
| License **decision** | UNAVAILABLE-PENDING-REVIEW | `oss/license-decision.md` status OPEN — owner-only | **blocks any public/OSS release** |
| SECURITY.md contact, repo visibility, package publishing | UNAVAILABLE-PENDING-REVIEW | `public-release-checklist.md` [BLOCKED — owner] | owner signoff |
| `REDIS_URL` wiring | EXPLICITLY-DISABLED | R01 F-03: declared in config, no consumer wired | harmless unused config; multi-instance SSE relies on resync (F-02) |

## Coverage summary

- Every merged capability from P00–A03 is classified above: **ACTIVATED-WITH-EVIDENCE** (the scoped release body), **EXPLICITLY-DISABLED** (mechanism present, shipped off, approval-gated), or **UNAVAILABLE-PENDING-REVIEW** (deferred/absent, not advertised).
- No unknown feature is implicitly live: each disabled row names the approval/review that would lift it, and each unavailable row fails closed in code (`FEATURE_UNAVAILABLE` / `adapter_not_implemented` / no route).
