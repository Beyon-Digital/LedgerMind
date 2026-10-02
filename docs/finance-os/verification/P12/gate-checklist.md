# P12 — Foundation gate checklist (§22.1)

Each §22.1 P12 criterion with the reviewer's verdict and the evidence pointer
(executed test names + files). Verdicts are based on tests the reviewer ran
personally on `0e179d85` — see `evidence.md` for commands and counts, and
`independent-review.md` for the audit of whether the assertions are real.

| §22.1 criterion | Verdict | Evidence |
|-----------------|---------|----------|
| **Existing tenants migrated in fixtures** | **PASS** | `finance_migration` 8/8: `fresh_tenant_expand_creates_complete_skeleton` (expand→real tenant fixture); `already_migrated_tenant_is_detected_not_duplicated`; `interrupted_backfill_resumes_without_duplicated_postings` (crash mid-backfill → mark_failed → resume → exactly 1 journal/event + 7 map rows — no dup); `deterministic_id_mapping_stability` (two maps of same rows → identical ids); `parity_report_compares_legacy_and_new_projection_rows`; `activation_gated_on_clean_parity_and_backfill`; `replay_context_switching_under_load_preserves_isolation`; `rollback_returns_tenant_to_pre_expand_state`. Plus `schema_diff` proving registered migrations == frozen Alembic-head goldens, and local-boot bootstrap applying m20261002_000114–000121 to a fresh seed tenant. |
| **Tenant/entity/book confinement** | **PASS** | `finance_authorization` 14/14 (subject↔membership confinement, cross-tenant deny), `finance_identity_provisioning::concurrent_same_key_converges` (8 racers → identical ids, 1 tenant row, 1 op row), `finance_evidence::cross_scope_references_fail_closed_without_leak` (`e_foreign.code()==e_missing.code()` — no oracle), `finance_jobs::replay_context_switching_*`, `db_routing` 1/1 (search_path routing), pre-existing `vault_integration` cross-tenant denial, `copilot_runs` 27/27. `finance_harness_fixtures::pool_tenants_are_isolated_and_teardown_leaves_nothing` proves tenant-level isolation of the substrate itself. |
| **Primary legacy parity** | **PASS** | `finance_posting::legacy_bridge_projection_parity` — kernel-posted journal (tenant A) vs direct `ledger::command::commit` (tenant B) produce identical normalized row sets on `projected_ledger_entries`/`chart_of_accounts`/`tax_postings` modulo ids. `finance_harness_replay` 2/2 (replay determinism). `finance_migration::parity_report_*` compares legacy vs new projection rows. `schema_diff` for schema-level parity. |
| **Period enforcement** | **PASS** | `finance_context` 7/7 incl. `concurrent_period_overlap_rejected` (two conns race overlapping ranges → exactly one wins `(ok,rejected)==(1,1)`, half-open boundary) and `finance_posting::posting_share_lock_blocks_close_for_update` (FOR SHARE guard blocks FOR UPDATE close → `PERIOD_CLOSED`; lock proven via `pg_stat_activity`, not sleeps). Guards read under the lock, never cached (P07 contract-impact #2). |
| **Idempotent command/receipt** | **PASS** | `finance_commands` 21/21 incl. `concurrent_same_key_submissions_linearize` (RaceGate(4) → committed==1, replayed==3, same command_id, 1 event + 1 receipt), `mid_uow_failure_leaves_no_partial_state`, `ledger_semantic_failure_rolls_back_entire_uow`, `killed_backend_mid_uow_leaves_nothing_and_recovery_is_truthful` (real `pg_terminate_backend`, zero partial rows, `resolve_outcome`→None), `duplicate_*`/`replay_*` receipt tests. |
| **Jobs/evidence/workflow** | **PASS** | `finance_jobs` 29/29: `competing_workers_claim_disjoint_jobs` (SKIP LOCKED disjoint sets), `expired_lease_reclaims_and_fencing_blocks_dead_owner` (`lease_lost:` fencing), `killed_backend_mid_finalize_reclaims_the_job`, outbox/inbox dedupe + dead-letter durability/resolution. `finance_evidence` 20/20: write-once/append-only triggers, provenance resolution, fail-closed cross-scope refs. `finance_workflow` 11/11: `stale_preview_rejection_marks_and_denies` (real `authorization_version` bump → `APPROVAL_STALE` + `status=Stale`), WorkItem + action-preview lifecycle, policy append-only. |
| **Local boot and existing clients preserved** | **PASS** | Server boots on dev-auth env: `GET /health` → 200; `POST /graphql` introspection → 200 + schema; guarded field unauth → 200 + GraphQL `UNAUTHENTICATED` error (never HTTP 401 — AGENTS.md shape preserved); REST `/api/v1/accounts` unauth → real 401, authed → 200; `/dev/token` mints. `@finops/web`: turbo lint exit 0; vitest **276/276** over 51 files. Pre-existing suites all pass unchanged (39/39 non-finance container tests, 160/160 default suite). |

## Summary

All seven §22.1 P12 criteria: **PASS** — every verdict is backed by tests
this reviewer executed on the reviewed SHA, against real Postgres
containers, with `docker info` green and `SKIP_DOCKER_TESTS` unset. Zero
ignored/skipped tests in either cargo suite.

One hygiene finding does not change the gate verdict but is recorded in
`decision.md`: `cargo fmt --check` fails on 51 files (12 pre-existing
non-finance, 39 finance/** introduced by merged lanes). Per §22.3 this drift
is reported precisely; P12 cannot fix code by rule.
