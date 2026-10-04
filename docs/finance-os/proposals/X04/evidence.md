# X04 simulation — isolated experimental scenario engine

Worker lane `simulation` / resource `simulation-domain` / branch
`devin/x04-simulation` off `finance-os/integration`.

## Gates run (from `apps/core`, `CARGO_INCREMENTAL=0`, one cargo process at a time)

| Command | Result |
|---|---|
| `cargo test` (default suite) | **196 passed / 0 failed / 0 ignored** (126 lib + 25 `finance_context_values` + 7 `finance_document_math` + 27 `finance_match_math` + 5 `finance_properties` + 1 `finance_receivables_shim` + 2 `golden_parity` + 3 `workspaces`) |
| `cargo test --manifest-path tests-container/Cargo.toml` | **582 passed / 0 failed / 0 ignored** across 60 test binaries — every suite incl. `schema_diff`, `reads_integration`, `perf_bench`, `db_routing` |
| `cargo test --manifest-path tests-container/Cargo.toml --test finance_simulation` | **12 passed / 0 failed / 0 ignored** (all Docker-backed, real testcontainers Postgres) |
| `cargo clippy --all-targets -- -D warnings` | **clean (0 warnings)** |
| `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | **clean (0 warnings)** |
| `cargo fmt --check` | **clean** |

`docker info`: OK (Server 29.7.2); no suite skipped. `SKIP_DOCKER_TESTS`
unset — the `skip()` gate never fired; every simulation test executed
against the shared `testcontainers` Postgres image
(`postgres:11-alpine` default, same as the X03 harness).

## What the suite proves (all on real Postgres via the P02 harness)

`tests-container/tests/finance_simulation.rs` — 12 `#[tokio::test]`
integration cases + 1 unit surface proof. Table contents are asserted
through SQL and through the public `service::*` surface, not mocks.

### Isolation — three legs (handoff §15.4)

- `simulation_context_is_a_one_way_downgrade` +
  `simulation::context::tests::surface_exposes_only_authority_free_accessors`
  — **types leg**: `SimulationContext` is derivable only FROM a
  `ResolvedExecutionContext`; it exposes entity/tenant/book/principal/
  correlation accessors and nothing else — no route, claims,
  capabilities, or context constructor. Service fns consume it;
  UoW/authority fns don't.
- `hostile_writes_inside_scenario_transactions_are_rejected` —
  **storage leg on a real engine**: raw `INSERT`/`UPDATE`/`DELETE`
  probes against `events`, `projected_ledger_entries`,
  `book_journals`, `book_journal_lines`, `book_heads`, `books`,
  `fiscal_years`, `fiscal_periods`, `book_calendar_guard`,
  `chart_of_accounts` issued INSIDE a simulation write transaction
  (guard armed via `SET LOCAL app.simulation_run = 'on'`) all abort
  with `simulation_no_authoritative_write:<table>`; the identical
  probes on a normal transaction succeed (guard inert). Service
  registration leg: scenario operations accept only the
  `SimulationContext` — there is no call signature by which scenario
  code reaches `ledger::command::commit`, a provider adapter, or the
  real posting writer.

### Pinned baseline (never live tables)

- `scenario_open_pins_the_manifest_and_discloses` — open loads the X03
  manifest row entity-scoped, refuses (`FORBIDDEN`) when the pinned
  book set/heads exclude the target book, stores `source_cutoff` +
  `assumptions` + `limits`, enforces `disclosure =
  'HYPOTHETICAL_SCENARIO_NOT_BOOKED'` at the CHECK.
- `pinned_baseline_ignores_postings_after_the_pin` — a journal posted
  AFTER the manifest's `recorded_heads` is captured never enters the
  scenario baseline (`baseline_net` pinned to the manifest's heads
  vector) even though the live account moved — proving the baseline is
  a pinned copy, not a live view.

### Hypothetical commands

- `hypothetical_post_validates_like_the_real_ledger` — hypothetical
  payload runs the real P07 `plan::decode` + account/dimension
  resolution: unbalanced payload fails `UNBALANCED_POSTING` verbatim;
  unknown account fails the same way the real poster fails; validated
  lines land ONLY in `simulation_journal_batches`/`_lines`.
- `hypothetical_writes_never_land_in_real_tables` — row counts of the
  authoritative surfaces are byte-identical before/after hypothetical
  posting; all lines present in `simulation_journal_lines`.

### Run + diff + disclosure

- `run_folds_diff_and_discloses_assumptions` — run materializes the
  pinned baseline, folds per-account `{baseline_net, hypothetical_net,
  delta}` with `format_money`-rendered NUMERIC(28,4), persists
  `simulation_runs` + `simulation_diff_reports`; report JSON carries
  disclosure, assumptions, source cutoff.

### Resource limits (unbounded simulation = defect)

- `resource_limit_trips_park_the_run` — `max_baseline_lines` below the
  pinned count and `max_hypothetical_lines` below the hypothetical
  count each produce a durable `PARKED` run with `parked_reason`;
  `statement_timeout` is armed from `max_statement_ms`; limit values
  outside `1..=CEILING` fail validation at open.

### Proposals-only promotion (never history merge)

- `apply_emits_reviewed_proposals_never_history` — apply creates
  `approvals` (state `REQUESTED`) + `work_items` +
  `simulation_proposals` rows with bound digests over operation
  `journal.post`; every `HYPOTHETICAL` batch transitions `PROMOTED`,
  scenario `PROMOTED`; authoritative row counts unchanged; re-apply
  refused (`CONFLICT`); ZERO rows land in `book_journals`,
  `book_journal_lines`, `book_heads`, `events`,
  `projected_ledger_entries`.

### Append-only artifacts

- `append_only_artifacts_reject_mutation` — UPDATE/DELETE probes on
  `simulation_journal_lines`, `simulation_baseline_lines`,
  `simulation_runs`, `simulation_diff_reports`, `simulation_proposals`
  all raise `append_only_violation:<table>`; headers (scenarios,
  batches) transition via `row_version` CAS.

### Read perimeter

- `read_perimeter_is_audit_read_gated_and_scoped` — `audit:read`-less
  principal denied (`FORBIDDEN`); scenario-keyed reads entity-scoped —
  a scenario id from another entity resolves `RESOURCE_NOT_FOUND`.

## Requirement coverage (handoff §15.4 / §25)

| Requirement | Proof |
|---|---|
| Isolation enforced in types (not a flag) | three-leg proofs above; hostile probes on real engine |
| Pinned snapshot input | manifest-loaded `source_cutoff`; heads-vector-pinned `simulation_baseline_lines` |
| Hypothetical commands reuse validated logic | P07 `plan::decode` verbatim; diff vs pinned baseline |
| Proposals-only promotion | `workflow::approval::request` per batch; zero history merge |
| Disclosure | CHECK-constrained `disclosure` + assumptions + cutoff on every artifact |
| Resource limits | row caps → `PARKED`; `statement_timeout`; ceiling validation |
| Experimental boundary | no perimeter wiring requested; module isolated; no authority widening |
| Money = Monetary_String/NUMERIC(28,4) | `render::format_money`; no float in the module |

§25 acceptance: "Simulation context cannot get real provider/ledger
authority" — proven by types + registration + storage fence;
"Resource limits and scope isolation pass" — PARKED proofs;
"No history merge into actual books" — byte-identical real-table
counts under apply.
