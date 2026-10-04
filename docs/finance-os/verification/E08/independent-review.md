# E08 — Independent review

The gate did not implement any of the merged code. This review audited the
enterprise wave's proofs by *reading the test code itself* on the integration
tip (`eba66e9`), checking that assertions are real, barrier-driven, and would
fail if the invariant broke — plus the §19.5 manufactured-green scan and the
TASKS.md/progress.json reconciliation.

## 1. Assertion-reality audit (read, not trusted)

Every test in the seven enterprise files was read. Sampling of what makes the
assertions real rather than decorative:

- **Journal arithmetic on raw rows.** `finance_fx.rs::baseline_settlement_recognizes_ten`
  asserts legs `(BANK,210,0) / (AR_CONTROL,0,200) / (FX_GAIN,0,10)` read from
  `journal_lines` SQL — a broken residual or a missing gain leg fails the tuple
  equality. `finance_schedules.rs::impairment_posts_approved_adjustment` asserts
  the exact `(IMPAIR_LOSS,200,0),(ACC_DEP,0,200)` pair.
- **Version pinning proven negatively.** `replay_binds_stored_version_not_today`
  pins v1 while a newer effective version exists, and asserts realized 0.0000 /
  legs 200/200 — if the engine silently re-priced at "today's" rate the test
  fails. `feed_update_never_rewrites_posted` publishes v3 *after* the settle and
  asserts the conversion row still binds v2.
- **Races are barrier-driven, not sleeps.** `finance_close.rs::posting_racing_close_serializes`
  holds a `FOR UPDATE` on the period row, then polls `pg_stat_activity` for a
  `wait_event_type='Lock'` waiter before releasing — the interleaving is forced
  and both directions are run. The only `sleep` in all seven files is the 10ms
  poll inside that bounded (500-iteration) `wait_for_lock_waiter` — a barrier
  probe, not a timing guess. `finance_revenue.rs::racing_recognition_converges`
  and `finance_intercompany.rs` use live concurrent executions with the same
  convergence assertion (exactly one journal).
- **Denials are asserted on state, not on error strings alone.** `initialize_denied_without_bound_approval`
  checks the book is still `DRAFT` after the APPROVAL_REQUIRED; `cross_entity_book_writes_are_denied`
  builds a real second entity+book row and asserts `rule_book_scope`;
  `crash_between_sides_is_compensated_as_new_effect` asserts the preparer's
  FORBIDDEN *and* that the original journal's 100.0000 debit still stands.
- **Approval binding is tested adversarially.** Wrong intent digest → FORBIDDEN
  (`accept_requires_bound_approved_counterpart_approval`); pending approval →
  APPROVAL_REQUIRED (multibook + intercompany); *denied command does not consume
  the approval* — the retry under a new key binds (intercompany FX accept);
  consumed approval on reopen → FORBIDDEN (close).
- **Immutability asserted at SQL level.** `ddl_is_idempotent_and_append_only_guards_fire`
  issues raw `UPDATE`/`DELETE` on `close_readiness_results` and expects the
  append-only trigger error; `contract_events_append_only` does the same on
  revenue events; E05's state-guard tests cover the ic_operations walls.

## 2. Manufactured-green scan (§19.5)

| Check | Result |
|-------|--------|
| `#[ignore]` in the 7 enterprise test files | **0** |
| `|| true` in the 7 files | **0** |
| Sleeps / timing guesses | **1 site** — the bounded `wait_for_lock_waiter` poll (500×10ms, returns bool the caller asserts); legitimate barrier mechanism, same class O06 accepted |
| Skipped DB suites recorded as passed | **None** — the only skip path is `SKIP_DOCKER_TESTS` env (unset) / `FinanceHarness::boot → None` (Docker 29.7.2 present); all suites executed; per-binary ignored=0 in the run log |
| Regenerated goldens / deleted assertions / edited tests | **None** — `git diff` of the wave touches no `tests/golden/` fixtures; no test file shows assertion deletion (spot-diffed E01/E02 merges) |
| `postgres:` image pin | `testcontainers` `Postgres::default()` → **`postgres:11-alpine`** (as in O06), confirmed in `tests/common` |
| Module DDL ↔ registered migration byte-identity | **7/7 `cmp`-identical**: fx↔000134, books↔000138, intercompany↔000139, consolidation↔000142, revenue↔000145, assets↔000147, close↔000149; all registered in `tenant_template/src/lib.rs` in sequence order (134→149) |
| Required suite actually green on the tip | **v1 `eba66e9`: NO** — `schema_diff::seaorm_sets_cover_alembic_head_ddl` FAILED (568/1/0); **v2 `5097c72`: YES** — 570/0/0 after the B-1 fix; see §7a. The v1 defect was found *by* the gate re-running §22.3, not manufactured green |

Observation (non-blocking): the filename date prefix on two wave migrations is
out of chronological order (`m20261004_000147` before `m20261003_000148`) — the
registry orders by sequence number, not the date string, so ordering is
correct; noted for tidiness only.

## 3. Authorization tested across pooled/silo entities — VERIFIED

- Consolidation fixtures deliberately mix tenant kinds: group on pool tenant A,
  subsidiary B on a **silo** tenant, subsidiary C on a **pool** tenant
  (`harness.pool_tenant` / `harness.silo_tenant`).
- `member_add_requires_source_membership` builds the `a_on_c=false` fixture:
  the group owner has no membership on C, and `member_add` → FORBIDDEN at the
  catalog proof step — group scope cannot widen to a plane the actor isn't a
  member of.
- `missing_subsidiary_makes_run_incomplete_not_silent` exercises the inverse:
  ending the entity_membership on C bumps `authorization_version` and the next
  run marks C MISSING → INCOMPLETE with a `source_missing` blocker.
- Intercompany authz: `sender_context_never_commits_counterpart_side` (sender
  can't resolve/post on the receiver plane; auditor FORBIDDEN),
  `cross_organization_counterpart_is_forbidden`, SoD on compensation
  (preparer can't mark or compensate).
- Revenue/schedules authz: `capability_gates_hold` (DATA_ENTRY without
  `policy:manage` FORBIDDEN on create; auditor read-only on position),
  `capability_and_scope_denied` (no `journal:post`; foreign tenant fails closed
  — the row doesn't exist in its schema).

## 4. Unsupported profiles explicitly unavailable — VERIFIED

See `profile-inventory.md`. Headline: lease profiles are DISABLED at birth and
unimplemented adapters cannot be approved into existence
(`adapter_not_implemented` beats a valid bound approval); non-`STRAIGHT_LINE_MONTHLY`
rev-rec, `ROLLUP` modifications, `DECLINING_BALANCE`, and minority ownership
all return `FEATURE_UNAVAILABLE` — never approximated, never faked.

## 5. TASKS.md / progress.json reconciliation for this wave

| Row | Ledger (TASKS.md) | Authoritative state | Drift |
|-----|-------------------|---------------------|-------|
| E01–E03, E05–E07 | merged_verified | merged_verified (progress.json + git) | none |
| **E04** | **planned** | **merged_verified** (`c2e079c` integrate, `d01f011` ledger entry, PR #99) | **STALE row** |
| **O06** | **planned** | **merged_verified** (`525266e`, ACCEPT) | **STALE row** |
| E08 | planned | this package | none |

Non-blocking nit (same class as O06's A02 row-count correction): the E04 and
O06 TASKS.md rows were never flipped to merged_verified. The progress.json
ledger and git history are authoritative and consistent; the table is stale.
Recommendation: controller re-syncs the table — no code impact.

## 6. No self-certification of accounting standards

The wave's own docs and tests stay inside the §14 boundary: tests assert
mechanical invariants (legs balance, versions pin, denials fire, state machines
hold). Nowhere does a test, proposal, or evidence file claim IFRS/GAAP/tax
conformance. The profile machinery makes unsupported treatments structurally
unreachable rather than claimed-implemented. This review likewise certifies
mechanics only.

## 7a. Suite defect found by the gate — B-1 (RESOLVED at `5097c72`)

The gate's own §22.3 re-run surfaced one failure that every lane-claimed green
missed: `schema_diff::seaorm_sets_cover_alembic_head_ddl` fails on `eba66e9`
(exit 101, assert at `schema_diff.rs:147`). Root cause (verified by `git blame`
+ list-diff): controller wiring commit `3cef665` ("wire X02: treasury module +
migration 000148 + fmt") inserted the 7 `treasury_*` entries in the hardcoded
`extra_tables` expectation **before** `tenant_tax_registrations`, breaking the
sorted-literal invariant the `assert_eq!` enforces. The actual migrated schema
is complete (237/237 fold-in tables; set-difference empty) — a test-data
defect, not a product defect. It is blocking regardless: the required suite
does not pass on the tip, and the gate records actual results.

Process note: the defect lived in a *controller-side wiring commit*
(`3cef665`), not in X02's reviewed lane diff — X02's `merged_verified` claim
predated the splice, and no post-wire container re-run caught it. The
controller fixed it on the tip (`5097c72`); this gate re-ran the container
suite end-to-end: **570/0/0 across 58 binaries** — including
`vault_integration` 1/0/0, which had never been reached in v1 because cargo
stops scheduling binaries at the first failure. Every lane-claimed per-binary
count the gate re-measured matched exactly (evidence.md worker-claimed table).

## 7. Stop-condition check (§19.5)

- No migration rewrites historic bytes (all wave migrations are additive;
  byte-identical to module DDL).
- Tenant isolation: proven negatively (foreign tenant fails closed) and
  structurally (search_path routing unchanged).
- No differing totals, no unsafe/ambiguous retry, no tests requesting live
  credentials, no fabricated facts — none found.
- Contract: `contract_version: 1` pinned in approval envelopes across lanes; no
  contract drift under workers.

**Independent-review verdict: clean.** Assertions across all seven enterprise
files are genuine and would fail on invariant breakage; zero manufactured
green; authorization proven across pooled/silo; unsupported profiles genuinely
disabled. The one suite defect this gate's own re-run surfaced (B-1, an
X02-wiring splice in a test literal — the gate's finding, not lane green) was
fixed by the controller at `5097c72` and re-verified green end-to-end. Two
stale TASKS.md rows remain as a non-blocking nit.
