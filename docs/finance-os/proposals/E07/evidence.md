# E07 — Evidence

Lane: `close` (`close-domain`). Branch `devin/e07-close` off
`finance-os/integration` @ `ec2e948` (E03 merged head). All commands
run from `apps/core/` with `CARGO_INCREMENTAL=0`, one cargo process at
a time, shared `target/` untouched. Container proofs run on real
Postgres via testcontainers (`testcontainers-modules 0.12.1`,
`postgres:17` image); `docker info` verified healthy before the suite.
`SKIP_DOCKER_TESTS` unset — every test below executed against a real
database.

## What the lane added

- `apps/core/src/finance/close/` — 12 files, ~4.3k lines:
  `mod.rs`, `types.rs` (definition/run/snapshot/result/signoff/
  invalidation rows + `command`/`effect` vocab + `CONTRACT_V1` +
  `CheckKind`×8: AR_AP_TIE_OUT, BANK_RECONCILED, INVENTORY_GL_TIE,
  SUSPENSE_REVIEW, SCHEDULED_POSTINGS, INTERCO_BALANCE,
  CONTROL_FINDINGS, OPEN_WORK_ITEMS), `error.rs` (17-code vocab,
  `From<ContextError|WorkflowError|EvidenceError>` preserves
  code/reason/next_action), `rows.rs` + `rowutil.rs` (parameterized
  SQL, `$n::text[]` ANY-binds), `checks.rs` (per-kind live evaluator +
  `source_signature` token), `readiness.rs` (evaluate_all → snapshot;
  `effective_results` derives STALE by recomputing tokens at read;
  `verdict_sets_equal`/`matching_verdict_set` signoff-carry rule),
  `runs.rs` (run lifecycle + signoff/evidence recording),
  `definitions.rs` (versioned lifecycle: create → activate → revise →
  retire behind row CAS), `gate.rs` (the commit gate — see below),
  `reopen.rs` (approval-bound reopen + invalidation ledger),
  `service.rs` (10 commands + 4 reads on `uow::execute`),
  `ddl.rs` + `migrations/tenant.sql` (9 tenant-local tables).
- `apps/core/tests-container/tests/finance_close.rs` — 13 real-DB
  proofs, ~2.1k lines, `#[path]`-include shim (identical bytes to the
  post-wiring build; `finance::close` self-maps so lane-internal
  `crate::finance::close::*` paths resolve).
- `docs/finance-os/proposals/E07/migrations/
  m20261004_0000ALLOCATE_create_finance_close.{rs,sql}` — request
  tenant_template **`000148`** (`migrations.json` head
  `…000147_create_finance_assets`, `next_unallocated` `000148`).
  `diff` against `src/finance/close/migrations/tenant.sql` →
  **byte-identical**.

## The commit gate (gate.rs)

`close.period.commit` (stage `SOFT_CLOSED` or `CLOSED`) executes inside
one `uow` transaction, in P07 lock order:

1. `FOR UPDATE` on the `fiscal_periods` row (postings racing the close
   hold `FOR SHARE` via `period_guard_for` — they serialize).
2. `lock_calendar_guard` on the book.
3. `get_fiscal_period` — predecessor-state assert + caller
   `expected_version` CAS.
4. **Live `evaluate_all`** — never the cached snapshot.
5. Hard gate: any non-green HARD check → `hard_blocker:<key>` denial.
6. Soft gate: non-green SOFT check → waive only when `waivable` +
   definition `waive_soft` policy + caller note ≤512 chars (verdict
   rewritten to WAIVED); else `soft_blocker:<key>`.
7. Evidence gate: `evidence_required` checks without a bound
   `close_run_evidence` row → `evidence_missing:<key>`.
8. Signoff gate: `required_signoffs` distinct principals must have
   attested a non-commit snapshot whose (verdict, source_version) set
   is byte-identical to the live evaluation → else `signoffs_missing`
   (zero attestations) or `signoffs_stale` (attestations exist but on
   moved data).
9. `write_snapshot(for_commit=true)` — the gate's own attestation,
   written on BOTH pass and deny (a denial leaves its evidence behind).
10. `context::transition_period` → `mark_run_committed` →
    `bump_close_epoch` (CLOSED stage only).

## Container suite — `finance_close.rs` (13/13)

| Test | Proves |
|---|---|
| `close_definition_lifecycle_is_versioned` | DRAFT cannot open runs; activate→revise→retire bumps `version` and writes a new check set; CAS on `expected_version`; retired definitions reject new runs |
| `definition_specs_validate_totally` | Bad specs (duplicate check_key, waivable hard check, blank owner, bad params) fail closed with typed errors |
| `readiness_is_source_versioned_and_stale_flagged` | Each result stores its `source_version` token verbatim; a posted journal moves `book_head`; stored `PASS` + moved token reads back `effective_verdict=STALE` — flagged, never green; the watermark-tokened check stays `PASS` (surgical flag); no `readiness_pct` exists |
| `cached_readiness_cannot_bypass_live_blocker` | Evaluate → all green snapshot; then a required work item appears; `period.commit` re-evaluates under the period locks and denies `hard_blocker:required_items` — the cached green is never consulted |
| `hard_blocker_holds_with_soft_checks_green` | HARD `required_items` FAIL denies even though the SOFT check carries a valid waiver; after resolving the item, SOFT `findings_info` FAIL waives (`waivable` + `waive_soft` + note) → SOFT_CLOSED, then CLOSED; CLOSED rejects postings `PERIOD_CLOSED` |
| `soft_blocker_holds_without_policy_or_note` | SOFT non-green without `waivable`/policy/note → `soft_blocker:<key>`; period stays OPEN |
| `evidence_and_signoff_gate_commit` | Gate order proven: evidence bound → `signoffs_missing`; signoff attests snapshot → commit lands SOFT_CLOSED then CLOSED with `signoffs_carried=1`; `close_run_evidence` + `close_signoffs` rows persisted |
| `signoffs_stale_when_source_moves` | Signoff attests a stored snapshot; a posting moves `book_head`; commit denies `signoffs_stale` — attestations never ride moved data |
| `denied_commit_persists_its_gate_snapshot` | A denied commit still writes a `for_commit` snapshot + result set — the gate's own attestation is durable evidence of the block |
| `posting_racing_close_serializes` | **Barrier**: holder takes period `FOR UPDATE`, close waits (observed via `pg_stat_activity` lock-waiter poll) → release → close commits; then a posting for the now-SOFT_CLOSED period fails `PERIOD_CLOSED`. Reversed: posting holds the period guard, close waits → posting lands in-period → close proceeds. Never both, never neither |
| `reopen_invalidates_dependent_snapshots_and_accepts_postings` | CLOSED period + seeded `temporal_snapshot_manifests` report → `reopen_bound_digest` → `request_approval` → `decide_approval(Approve)` → `period_reopen` writes `close_invalidations` rows (`READINESS_SNAPSHOT` per snapshot, `REPORT_SNAPSHOT` for the intersecting manifest, `PERIOD_MARK`), bumps `reopen_epoch`, leaves history byte-identical; the reopened period accepts a posting; the consumed approval cannot arm a second reopen |
| `locked_period_never_reopens` | `transition_period` to LOCKED, then reopen → kernel-coded `PERIOD_CLOSED` denial — LOCKED stays terminal |
| `ddl_is_idempotent_and_append_only_guards_fire` | `TENANT_DDL` applies twice cleanly; `BEFORE UPDATE`/`BEFORE DELETE` on `close_readiness_results` raise `close-domain rows are append-only facts` |

## Verification commands (actual runs, this box)

```bash
cd apps/core
CARGO_INCREMENTAL=0 cargo test
#   126 + 25 + 7 + 27 + 5 + 1 + 2 + 3 = 196 passed, 0 failed, 0 ignored
docker info                                             # healthy
CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml
#   549 passed, 0 failed, 0 ignored  (finance_close 13/13)
CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings          # clean
CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml \
    --all-targets -- -D warnings                                       # clean
cargo fmt --check                                                     # clean
```

**Zero skipped tests.** The receivables suite's
`concurrent_allocations_linearize_without_drift` failed once as a
timing flake (not this lane's code — `finance_receivables` does not
touch `close`); it passed standalone and on the full-suite re-run
above. The lane may not touch it (allowed paths only) — flagged for
the controller.

## Hard-rule conformance

- No `|| true`, no skipped DB suites, no regenerated goldens, no empty
  handlers, no deleted assertions, no sleeps (the race test polls
  `pg_stat_activity` — a bounded deterministic wait, not a `sleep`).
- **No checkbox close** — `period.commit` re-evaluates every check
  live under `FOR UPDATE` + calendar guard before any transition; the
  cached snapshot is never consulted by the gate.
- **No fake readiness percentage** — readiness is the ordered result
  set with per-check `source_version` tokens and `evaluated_at`;
  `run_get` carries `effective_verdict` (STALE derived), never a number.
- **No bypass via cached checks** — signoffs carry only when the live
  evaluation is byte-identical to the attested set.
- **Source-versioned** — every stored verdict pins the token it was
  evaluated against; a green on moved data is STALE-flagged at read
  and denied at the gate.
- **Reopen** — writes the append-only `close_invalidations` ledger +
  epoch bump; `temporal_snapshot_manifests` rows are never mutated;
  the reopened period accepts postings per the P04 lock protocol.
- Money stays `render::format_money` / NUMERIC(28,4) — no floats; the
  checks read `debit_amount - credit_amount` as NUMERIC and render
  strings.
- Lock ordering follows §6.5/P07: period row `FOR UPDATE` → calendar
  guard → evaluation reads → transition. No external network calls
  inside the gate transaction.
- Only allowed paths touched: `src/finance/close/`,
  `tests-container/tests/finance_close.rs`,
  `docs/finance-os/proposals/E07/` — `git status` confirms.
