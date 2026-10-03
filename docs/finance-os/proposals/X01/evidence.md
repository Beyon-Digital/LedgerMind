# X01 — Evidence

Lane: `devin/x01-controls` off `finance-os/integration`.
Engine: testcontainers `postgres:11-alpine` (the harness default image in
`tests-container/tests/common/mod.rs`); `docker info` OK at run time.

## Commands run (CARGO_INCREMENTAL=0 throughout, one cargo process at a time)

```bash
cd apps/core
cargo fmt --check                                              # see note below
CARGO_INCREMENTAL=0 cargo test                                 # default suite
docker info                                                    # container gate
CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml
CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings
CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings
```

## Results

| Suite | Executed | Failed | Skipped |
|---|---|---|---|
| `cargo test` (lib + tests/* + doc-tests) | 196 | 0 | 0 |
| `tests-container` FULL suite (`--no-fail-fast`, 47 binaries, real Postgres) | 450 | 0 | 0 |
| `tests-container --test finance_controls` | 12 | 0 | 0 |
| `clippy --all-targets -D warnings` (lib) | pass | — | — |
| `clippy tests-container --all-targets -D warnings` | pass | — | — |

`cargo fmt --check` reports diffs ONLY in files already committed on
`finance-os/integration` — `src/finance/books/{batch,init,legs,maps,service}.rs`
import ordering plus the controller-owned migration sources
(`m20261002_000116/117/119/120/121/124`, `m20261003_000134`,
`m20261003_000138`) — pre-existing drift, zero diffs in lane files
(`src/finance/controls/**`, `tests-container/tests/finance_controls.rs`,
`docs/finance-os/proposals/X01/**`).

Note on run history: a first full-suite pass (fail-fast, without
`--no-fail-fast`) observed one transient failure —
`finance_receivables::concurrent_allocations_linearize_without_drift`
lost a race to a real `ar_settlement_sources_pkey` collision inside its
own concurrency probe and aborted the run before later binaries. The
same test passes solo and inside the `--no-fail-fast` full run above
(18/18). The probe lives in the receivables lane's merged code; X01
touches nothing it queries. Recording it here as a flake candidate for
the controller, not silently rerunning.

## What the container proofs cover (tests/x01_* in `finance_controls.rs`)

- `x01_firing_control_materializes_dedupe_keyed_work_item` — connector-
  freshness fires on a stale `psp_connections.last_event_at`; exactly one
  `CONTROL_FINDING` WorkItem keyed `ctrl:{key}:{subject}`; **re-fire
  mints no second item** (work_item_count stable, finding deduped).
- `x01_ack_does_not_resolve_finding` — `controls.alerts.acknowledge`
  moves the finding OPEN→ACKED and (P10-legally) snoozes the item; the
  anomaly is still present and the next evaluation still reports FIRING
  with the same subject — **ack is not a repair**.
- `x01_ack_survives_metric_drift_material_change_reopens` — an ACKED
  finding stays ACKED while the metric drifts (age/counters move but
  `metric.signature` is equal), and reopens ACKED→OPEN with
  `finding_version+1` only on a signature (material) change.
- `x01_auto_resolution_requires_new_source_evidence` — once the source
  is genuinely repaired, the next evaluation produces
  `control_evaluated_clean` on the linked WorkItem and the finding goes
  RESOLVED; a stale-source evaluation does NOT resolve it.
- `x01_stale_source_verdict_unavailable_not_clean` — policy
  `source_max_age_secs` + watermark behind cutoff ⇒ verdict UNAVAILABLE,
  `reason=source_stale`, watermark + lag recorded; no false clean.
- `x01_missing_source_tables_verdict_unavailable` — source relations
  absent ⇒ UNAVAILABLE, `reason=source_missing`.
- `x01_verdict_carries_policy_version_and_inputs` — evaluation row +
  `inputs` JSON carry `control_version`, `policy_revision`, effective
  `params`, cutoff, subjects — "threshold policies explain results".
- `x01_failed_execution_converges_on_dead_letter_work_item` — a
  `dead_letters` row materializes `dead-letter:{id}` — the SAME dedupe
  key the P10 dead-letter projector uses, so the control converges
  instead of duplicating alerts.
- `x01_terminal_work_item_refire_supersedes` — when the linked item has
  gone RESOLVED/DISMISSED/SUPERSEDED while the anomaly persists, the
  refire rotates to `{dedupe}#v{finding_version}` and mints a fresh OPEN
  item (P10's transition guard forbids in-place reopen) — the alert
  never stays silent.
- `x01_evaluation_writes_no_domain_state` — snapshots of
  `psp_connections`, `bank_statement_lines`, `work_items`,
  `dead_letters`, `payment_records`, `evidence_links`,
  `recon_sessions` are byte-identical across a firing evaluation: only
  `control_*` + `work_items` rows are written. **No autonomous
  financial effects.**
- `x01_health_report_exposes_freshness` — `service::health` returns the
  per-control line (version, verdict, watermark, `source_lag_secs`,
  open/acked counts).
- `x01_reads_require_audit_read_mutations_require_policy_manage` —
  DATA_ENTRY is FORBIDDEN on health/findings/evaluate/register;
  EXTERNAL_AUDITOR (scope `ledger:read`) reads; COMPANY_OWNER (scope
  `workspace:write`) mutates.

## Wired/verified boundary

The module is NOT in `finance/mod.rs` (controller-owned) — it is
compiled byte-identically through the `#[path]` shim in the container
test, and the same bytes run green under `cargo check`+`clippy` inside
`tests-container`. Wiring asks: `pub mod controls;` +
tenant_template migration id `000140` (registration.md §1–2).
