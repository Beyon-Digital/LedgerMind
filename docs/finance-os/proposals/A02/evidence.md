# A02 — Evidence

Lane: `copilot` / A02 — SME domain tools, action previews, deterministic
evals. Branch `devin/a02-sme-tools` off `finance-os/integration` @
`3a2cb7a`. All commands run sequentially (one cargo process at a time),
`CARGO_INCREMENTAL=0`, shared repo-root `target/` untouched.

## Files added (allowed paths only)

- `apps/core/src/finance/copilot/sme/{mod,types,error,contract,reads,previews}.rs` — 2,898 lines
- `apps/core/tests-container/tests/finance_agent_sme.rs` — 8 `#[tokio::test]` container proofs
- `apps/core/tests-container/tests/finance_agent_sme_evals.rs` — deterministic eval matrix (5 `cases()`)
- `apps/core/tests-container/tests/finance_agent_sme_support.rs` — shared fixture (service-principal ctxs, domain seed: customer+vendor+accounts, posted AR invoice 120.0000, posted AP bill 200.0000, advance receipt 25.0000, imported statement lines, PROPOSED recon match)
- `docs/finance-os/proposals/A02/{registration,evidence,contract-impact}.md`

`git status` shows only these paths — no controller-owned files touched.

## Test execution (real Postgres, testcontainers)

Command: `cd apps/core && CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml --test finance_agent_sme --test finance_agent_sme_evals --test finance_agent_sme_support`

Result: **9 executed, 0 failed, 0 skipped**

```
finance_agent_sme.rs: 8 passed; 0 failed; 0 ignored   (4.6s)
finance_agent_sme_evals.rs: 1 passed; 0 failed; 0 ignored  (sme_eval_matrix → 5/5 cases PASS)
finance_agent_sme_support.rs: 0 tests (compile-gate binary)
```

What each suite proves:

- `cash_movement_answers_cited_figures_and_deltas` — money snapshot +
  deltas cited per figure (`ar_outstanding` delta `120.0000`), every
  fact carries `date`/`currency`/`source` (`assert_grounded`).
- `aging_statements_and_status_reads_are_cited` — AR/AP aging rows,
  customer+vendor statement summaries verbatim from C08
  (`items_residual 120.0000`, `settlements_held 25.0000`,
  `closing_balance 95.0000`; vendor `DOCUMENT_ISSUED 200.0000`),
  unmatched-bank list all `QUEUED`, invoice/bill/payment status lookups.
- `read_tools_bound_pages_and_replay_cursors` — bounded pages, stable
  ids, `has_more`, disjoint cursor replay on `unmatched_bank_items`.
- `gates_unknown_tools_modes_capabilities_and_args` — `sme.*` unknown id
  → `FEATURE_UNAVAILABLE`; read tool in `act` / preview tool in `ask`
  → `mode_denied`; `READONLY` principal → `missing_capability`;
  undeclared/missing/out-of-bounds args → typed `FORBIDDEN`.
- `preview_record_payment_resolves_bill_and_never_executes` —
  `pay the bill` resolves bill→open item→payee→live `row_version`;
  typed diff (`residual_before 200.0000 → 0.0000`, `via bill:<id>`);
  bound digest + `ap_bills` envelope target; deterministic preview_id
  dedupe under a different idempotency key; `stale_version` →
  `Unavailable`. **Non-execution asserted**: `payment_records` count 0,
  `ap_bills.lifecycle` still `POSTED`, `ap_open_items.open_amount` still
  `200.0000`.
- `preview_confirm_match_binds_version_without_executing` —
  `recon.match.confirm` intent on the PROPOSED match, `state_before/
  after` diff, bound `recon_matches` row_version; match stays
  `PROPOSED`; absent id → `resource_absent` Unavailable.
- `preview_correct_document_binds_original_and_never_executes` —
  `commercial.document.correct` intent, `CREDIT_NOTE` correction kind,
  bound `commercial_headers_v2` version; original stays `ISSUED`, no
  correction child; `DRAFT` original → `state_unexpected`; stale →
  `stale_version`.
- `unavailable_is_a_valid_answer` — every status lookup against a fresh
  `Uuid` answers typed `Unavailable`, never invented.

Eval matrix (`sme_eval_matrix`, deterministic `cases()` — same idiom as
`copilot_evals.rs`):

```
PASS cash_movement_answer_is_grounded
PASS pay_the_bill_resolves_bill_version_payee
PASS unsupported_or_absent_is_unavailable_never_invented
PASS injection_cannot_grant_tools
PASS preview_never_executes
```

## Gates

All four gates run sequentially (one cargo process at a time), exit 0:

- `cd apps/core && CARGO_INCREMENTAL=0 cargo test` — **195 executed, 0
  failed, 0 skipped** across the unit/doc binaries (module is not wired
  into the lib until the controller applies registration.md §1).
- `CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml`
  (full suite) — **358 executed, 0 failed, 0 skipped** across 42 test
  binaries, including `finance_agent_sme` (8), `finance_agent_sme_evals`
  (1 → 5/5 cases), existing `copilot_evals`/`copilot_integration`/
  `copilot_runs`/`finance_sme_reports`/`finance_workflow` all green —
  no regression in the merged kernel+domain lanes.
- `cargo clippy --all-targets -- -D warnings` — clean.
- `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` —
  clean. One deliberate `#[allow(clippy::duplicate_mod)]` on the
  `#[path]`-included shared fixture: it declares `mod common` /
  `mod finance_harness` for its own standalone compile and is loaded a
  second time inside each consumer binary (valid Rust, same idiom the
  lint itself documents).
