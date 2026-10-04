# A03 — Evidence

Worker lane `copilot` / A03 — controlled specialist-agent and automation
profiles. Branch `devin/a03-enterprise-agent` off `finance-os/integration`.

## Test inventory — `tests-container/tests/finance_agent_enterprise.rs`

Real Postgres via testcontainers (Docker 29.7.2 on the lane box — the DB
suites ran for real, zero skipped). 11 tests:

| Test | Proves |
|---|---|
| `profiles_are_strict_subsets` | `validate_profiles()` mechanically re-proves every profile row is a subset of the live tool registry (tool resolves, capability ceiling covers contract needs, effect ceiling holds, mode overlap, declared bounds ≤ contract's). 4 profiles; controller-reviewer is READ-ceiling only. |
| `profile_gate_denies_outside_allowlist_even_when_prompted` | Hostile-prompt wall: an AP profile naming `sme.preview_record_receipt` / `sme.preview_confirm_match` gets `profile_tool_denied` before the contract is consulted; reviewer profile gets `profile_mode_denied` on `act`; a **user** principal gets `profile_principal_denied` (profiles bind service principals only); unknown profile/tool → `FEATURE_UNAVAILABLE` (no oracle); `limit:10000` → `profile_budget_exceeded`; positive paths resolve. |
| `durable_automation_emits_constrained_jobs` | NEEDS_REVIEW row dispatches nothing; after `activate` the sweep enqueues `agent.automation.run` (dedupe `agent-automation:{id}:{seq}`), a real P08 worker claims/executes/finalizes it (job SUCCEEDED, bounded result journal), run_seq advances per run. |
| `cancelled_automation_cancels_its_jobs` | `agent.automation.cancel` lands CANCELLED on the definition and cancels the outstanding QUEUED job pre-claim; the worker pass claims 0 and the job row is CANCELLED. |
| `emitted_preview_is_an_artifact_never_a_ledger_write` | A TOOL_PREVIEW emission produces a P10 `action_previews` artifact (bound-approval requirement) — `payments` row count unchanged. Agents have no ledger-write path at all. |
| `out_of_profile_emission_dead_letters` | An automation row whose stored action names a tool outside its profile's allowlist (tampered post-registration) is re-gated at execution and dead-letters permanently — never executes. |
| `unmappable_legacy_import_lands_disabled_and_never_activates` | Legacy `ai_automation_definitions` row with cron trigger + steps + `postTaxedEntry` action imports DISABLED/UNMAPPED/LEGACY_IMPORT with reason codes in `import_report`; `activate` refuses with `automation_unmapped`; sweep emits nothing. |
| `mapped_legacy_import_reviews_then_runs` | A fully-mappable legacy row (interval + `tool.invoke` on an allowed read) lands NEEDS_REVIEW/MAPPED; activates to ACTIVE; re-import dedupes on `legacy_definition_id`. |
| `eval_harness_refuses_production_data_and_uncapped_spend` | `PRODUCTION_MIRROR` dataset insert refused by schema CHECK; `SYNTHETIC_APPROVED` registers; `max_cost_micros=0` → `eval_cap_required`; caps over `MAX_EVAL_*` ceilings → `eval_cap_exceeded:*`. |
| `eval_run_scores_within_caps_and_reports` | Eval run rides a durable `agent.eval.run` job; completes with cases_scored/tokens/cost inside declared caps; the provider boundary is an injected `ModelAdapter` — no provider call in CI. |
| `eval_run_budget_exhausts_instead_of_overrunning` | Token cap of 200 against 100/case × 3 cases lands `BUDGET_EXHAUSTED` with exactly 2 scored — never overruns. |

## Gate results (lane box, `CARGO_INCREMENTAL=0`)

- `cargo test --manifest-path tests-container/Cargo.toml` — **61 test targets, 581 passed, 0 failed, 0 ignored** across the whole container suite (real Docker 29.7.2). Lane target: `finance_agent_enterprise` — **11 passed, 0 failed, 0 ignored**.
- `cargo test` (core default suite) — 10 targets green, 0 failed, 0 skipped; the module is not linked into `core_lib` (controller owns `finance::copilot::mod`), so the suite is unaffected.
- `cargo clippy --all-targets -- -D warnings` (apps/core) — clean.
- `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` — clean.
- `cargo fmt --check` — clean for all A03 files. Note: `cargo fmt --manifest-path tests-container/Cargo.toml --check` reports ~200 pre-existing diffs in **other lanes'** tracked test files (fmt drift already on integration HEAD; outside this lane's allowed paths, left untouched).

## §25 acceptance mapping

- "Profiles cannot expand tool/role authority" — `validate_profiles()` +
  the 7-step `gate::check_invoke` run before every dispatch and again
  inside each emitted job's handler.
- "Legacy automation imported disabled unless safely mapped" — cron /
  steps / non-tool actions → DISABLED+UNMAPPED permanently; full-mapping
  rows land NEEDS_REVIEW and still require `policy:manage` activation.
- "Provider eval uses approved synthetic data and cost caps" — provenance
  CHECK + code gate; mandatory positive caps under `MAX_EVAL_*`;
  `ModelAdapter` injected (scripted in tests).
