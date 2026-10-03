# E05 — Evidence

Real-Postgres proofs in
`apps/core/tests-container/tests/finance_intercompany.rs`
(testcontainers, `postgres:11-alpine`; the byte-identical
`intercompany::TENANT_DDL` proposed as migration
`m20261003_0000ALLOCATE_create_finance_intercompany`). Every command
runs through the real `uow::execute` — envelopes, idempotency keys,
`SET LOCAL search_path`, capability gates — and every money assertion
reads raw SQL on `book_journal_lines` / `ic_operations` / the P08
`outbox_*`/`inbox_*` tables / P10 `work_items`/`approvals`.

## The fixture — two real data planes

`Pair` provisions **two tenants in different routing targets** (pool +
silo) whose entities share one organization in the global catalog, then
drives the saga across the wire for real: side A's command stages an
outbox event in tenant A's transaction; `IcTransport` delivers it by
`routing::resolve_target` + `with_tenant_connection` to tenant B's
`inbox_messages`; `worker::process_inbox_once` on B's plane runs
`IcInbox` under **B's own** `ResolvedExecutionContext`. No shared
transaction ever spans the two databases (ADR-07) — only durable
outbox rows, inbox dedupe and CAS-guarded state moves.

| Proof | What it shows |
|---|---|
| `full_saga_reaches_reconciled_across_two_databases` | §14.5 normative end to end: `operation.prepare` on A → `operation.commit` posts side-A journal (`DR INTERCOMPANY_DUE_FROM / CR expense`) + stages `ic.intent.v1` in-transaction → transport lands it in B's inbox → B's inbox stages row `PENDING_ACCEPTANCE` **v1 already carrying `approval_id`** + `IC_COUNTERPART_PENDING` item → receiver approves (P10) → `counterpart.accept` verifies the binding (`source_version` match) posts side-B journal (`DR expense / CR INTERCOMPANY_DUE_TO`) + consumes the approval + stages `ic.committed.v1` → A flips `SIDE_B_COMMITTED` + `IC_RECONCILE_DUE` → `operation.reconcile` → A `RECONCILED` + `ic.reconciled.v1` → B `RECONCILED`, items resolved. Due-from on A's plane, due-to on B's — never the same table, never one transaction. |
| `side_commit_alone_leaves_visibly_partial_operation` | One-side commit does NOT complete the group: after `operation.commit` A reads `SIDE_A_COMMITTED` with `detail.counterpart.state = 'PENDING_ACCEPTANCE'`, B reads `PENDING_ACCEPTANCE` with its own approval/work item — the half-committed operation is visible on BOTH planes, not hidden. `is_partial` true on both. |
| `replay_and_redelivery_never_duplicate_due_to_due_from` | `transport.deliver` run TWICE on the same outbox delivery: second proof returns `{duplicate: true}` from inbox dedupe — B's `ic_operations` count stays 1. Re-running `counterpart.accept` under a FRESH command key against the consumed approval surfaces `APPROVAL_STALE` (binding verified before state check) — zero second journal on B; `journal_lines` counts for both due-to and due-from legs stay exactly 1; `uow` replay of `operation.commit` converges on the same `committed_journal_id`. |
| `sender_context_never_commits_counterpart_side` | `counterpart.accept` executed with **A's** context (A's entity, A's caps) on A's plane: NOT_FOUND/FORBIDDEN — the saga row on A is `recorded_side='A'` and accept only operates on the B copy under B's context. Sender authorization can never impersonate the receiver; B's accept requires B's `journal:post` + B's bound approval. |
| `counterpart_rejection_drives_compensation_required` | B rejects the intent (`counterpart.reject` under B ctx, approval transitions REJECTED) → `ic.rejected.v1` → A flips `SIDE_A_COMMITTED → COMPENSATION_REQUIRED` and files a REQUIRED `IC_COMPENSATION_REQUIRED` work item. The committed side-A journal is untouched — the group now waits on a second authorized actor. |
| `crash_between_sides_is_compensated_as_new_effect` | The recovery path: A committed, B never accepts (intent lost / drive failed) → `operation.compensation_required` by a DIFFERENT principal (SoD: `prepared_by` is denied both here and on compensate) → `operation.compensate` posts a NEW mirror journal (`DR expense / CR INTERCOMPANY_DUE_FROM` reversed legs) on A's plane, state `COMPENSATED`, `ic.compensated.v1` → B's PENDING row flips `COMPENSATED` and its approver item resolves. Original commit journal still posted — compensation is an authorized new effect, never a deletion (DELETE is trigger-denied outright). |
| `accept_requires_bound_approved_counterpart_approval` | `counterpart.accept` without an approval → `APPROVAL_REQUIRED`; with an approval bound to different material / wrong `source_version` → `APPROVAL_STALE`; approved-but-foreign operation → denied. The B row lands `PENDING_ACCEPTANCE` at v1 carrying `approval_id` — the approval is requested BEFORE the insert against the deterministic `operation_id`, so `verify_binding`'s `source_version` equality holds at first touch. |
| `foreign_functional_counterpart_books_through_bound_rate` | Counterpart book functional currency differs (EUR on B, USD on A): B's accept resolves `rate_version_id` through `fx::rates::require_bound`, converts the transaction amount BEFORE `commit_journal`, and posts the journal in B's functional — provenance at `detail->'committed'->'conversion'` (`rate_version_id`, `rate_id`, direction). No 1:1 fallthrough: a missing bound rate fails `RATE_REQUIRED` with no row. |
| `cross_organization_counterpart_is_forbidden` | `operation.prepare` naming a counterpart entity in a DIFFERENT organization (fresh org + entity on another plane) → `FORBIDDEN` — the catalog check (`counterpart_tenant` on `registry.catalog`) requires same-organization + ACTIVE counterpart before the intent can exist. |
| `ddl_is_idempotent` | `TENANT_DDL` applied twice on the same schema — second pass is a clean no-op (unit test, no DB). |

## Negative invariants asserted

- **No fake atomicity**: every side commits inside its own tenant tx;
  cross-plane movement is outbox-stage (in-tx) → durable delivery →
  inbox dedupe → receiver-tx. A killed drive simply re-delivers —
  dedupe makes re-drive free.
- **No impersonation**: B's row is only ever mutated under B's
  `ResolvedExecutionContext` (the inbox handler is constructed with
  B's ctx); accept requires B's approval bound to B's row version.
- **No deletion-compensation**: `ic_append_only` denies DELETE on
  `ic_operations`; `ic_state_guard` freezes identity fields, CAS-bumps
  `row_version`, whitelists per-side edges, and makes
  committed/compensation journals write-once. The committed journal
  row-set is byte-identical after compensation.
- **Partial visibility**: `OperationView.is_partial` and
  `detail.counterpart` expose the half-committed state on both planes —
  a one-sided commit is never presented as complete.
- **Conflict honesty**: late contradictory events
  (committed-after-terminal, rejected-after-committed,
  compensated-after-committed-B) file `IC_CONFLICT` work items and
  leave committed facts untouched — never silent overwrite, never a
  dead-letter that hides the divergence.
- **Exactness**: money `NUMERIC(28,4)` via `render::format_money`
  everywhere; `intent_digest` re-hashed on receipt; frozen treatment
  enforced by CHECK (`A → INTERCOMPANY_DUE_FROM` debit,
  `B → INTERCOMPANY_DUE_TO` credit).

## Suite results (2026-10-03, `devin/e05-intercompany`)

- `cd apps/core && CARGO_INCREMENTAL=0 cargo test` — **195 passed /
  0 failed / 0 ignored** (125 lib + 70 integration/doc; the lane isn't
  wired into `mod.rs` until the controller registers it — this run
  proves the rest of the tree unchanged).
- `CARGO_INCREMENTAL=0 cargo test --manifest-path
  tests-container/Cargo.toml --test finance_intercompany` —
  **10 passed / 0 failed / 0 ignored** (9 real-DB proofs + 1 DDL
  idempotency unit test), 6.60s, postgres:11-alpine via testcontainers.
- `CARGO_INCREMENTAL=0 cargo test --manifest-path
  tests-container/Cargo.toml` (full container suite) — **410 passed /
  0 failed / 0 ignored** across all test binaries (includes the 10
  intercompany proofs; Docker-backed Postgres, no skips).
- `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings` —
  **clean**.
- `CARGO_INCREMENTAL=0 cargo clippy --manifest-path
  tests-container/Cargo.toml --all-targets -- -D warnings` —
  **clean**.
- `cargo fmt --check` — lane files clean (`rustfmt --edition 2021`
  applied to `src/finance/intercompany/*.rs` and
  `tests/finance_intercompany.rs` only; pre-existing fmt drift in
  sibling lanes' files untouched).
- DB engine: PostgreSQL 11 (testcontainers `postgres:11-alpine`).
