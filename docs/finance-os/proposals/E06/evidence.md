# E06 — Evidence

Lane: `consolidation` (`consolidation-domain`). Branch
`devin/e06-consolidation` off `finance-os/integration` @ `27dc12a`.
All commands run from `apps/core/` with `CARGO_INCREMENTAL=0`, one
cargo process at a time, shared `target/` untouched. Container proofs
run on real Postgres via testcontainers
(`testcontainers-modules 0.12.1`, `postgres:17` image); `docker info`
verified healthy before the suite.

## What the lane added

- `apps/core/src/finance/consolidation/` — 10 files, ~5.0k lines:
  `mod.rs`, `types.rs` (specs/rows/enums + `command`/`effect`/
  `blocker` vocab + `CONTRACT_V1`), `error.rs`, `rows.rs`,
  `rowutil.rs`, `catalog.rs` (source-grant proof against
  `entity_memberships` + `authorization_version`), `snapshot.rs`
  (read-only source-plane sweep: book heads/journals + E05
  `ic_operations` rows, one short tx per plane), `build.rs`
  (deterministic run assembly — translation, mapping, elimination
  matching, blockers — zero I/O), `service.rs` (12 commands + 4
  reads), `ddl.rs` + `migrations/tenant.sql` (9 group-plane tables,
  fact-table append-only triggers, CAS guards).
- `apps/core/tests-container/tests/finance_consolidation.rs` — 8
  real-DB proofs, ~1.4k lines, `#[path]`-include shim (identical bytes
  to post-wiring build).
- `docs/finance-os/proposals/E06/migrations/
  m20261003_0000ALLOCATE_create_finance_consolidation.{rs,sql}` —
  request tenant_template **`000140`**
  (`migrations.json` head `…000139_create_finance_intercompany`,
  `next_unallocated` `000140`). `diff` against
  `src/finance/consolidation/migrations/tenant.sql` → **byte-identical**.

## Container suite — `finance_consolidation.rs` (8/8)

| Test | Proves |
|---|---|
| `missing_subsidiary_makes_run_incomplete_not_silent` | Ending the actor's source membership after member.add → run `INCOMPLETE`; manifest row names the subsidiary `MISSING` + `source_missing` blocker while sibling stays `INCLUDED` — never silently-complete |
| `member_add_requires_source_membership` | `member.add` FORBIDDEN when the actor holds no ACTIVE membership on the source — group permissions can't widen access |
| `complete_run_eliminates_matched_pair_and_preserves_drilldown` | Cross-plane pair (pool sub B + silo sub C): matched E05 `correlation_id` + REVIEWED rule → `COMPLETE`; TRANSLATED + ELIMINATION `cons_journals` carry `source_journal_id`/entity/book lineage; drilldown shows translated + elimination lines citing the subsidiary journal; subsidiary `book_heads`/`book_journals` byte-identical; `to_regclass` proves no `cons_*` tables on source schemas |
| `unmatched_intercompany_blocks_completeness` | One-sided committed IC (B committed, C side PENDING) → `INCOMPLETE` with `ic_unresolved`/`ic_half_open` and `cons_eliminations` row `UNRESOLVED`, `cons_journal_id` NULL |
| `unreviewed_rule_blocks_and_self_review_denied` | Self-review → FORBIDDEN; run with unreviewed rule → `elimination_rule_missing`, zero ELIMINATION journals |
| `eur_subsidiary_translates_at_pinned_rate` | EUR functional sub: EUR 10.0000 → USD `20.0000` at the group's pinned `rate_version_id`; line stores both `source_debit`/`source_currency` and reporting amount |
| `minority_ownership_is_unsupported` | `ownership_pct = 60` → FEATURE_UNAVAILABLE (bounded treatment until accounting-profile review) |
| `run_replay_is_idempotent` | Same idempotency key → replay receipt, one `cons_runs` row |

## Verification commands (actual runs, this box)

```bash
cd apps/core
CARGO_INCREMENTAL=0 cargo test
#   126 + 25 + 7 + 27 + 5 + 1 + 2 + 3 = 196 passed, 0 failed, 0 ignored
docker info                                             # healthy
CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml
#   445 passed, 0 failed, 0 ignored  (finance_consolidation 8/8)
CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings          # clean
CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml \
    --all-targets -- -D warnings                                       # clean
```

**Zero skipped tests.** Re-verified after formatting:
`--test finance_consolidation` → 8/8.

### `cargo fmt --check` — lane clean, pre-existing drift outside paths

`rustfmt --edition 2021 --check` is **CLEAN on all 10 files of
`src/finance/consolidation/` and the test file**. Crate-wide
`cargo fmt --check` still reports diffs confined to pre-existing E02
`src/finance/books/{batch,init,legs,maps,service}.rs` import-ordering
drift committed on the integration branch (E02's `use` order predates
the current rustfmt grouping) — controller-owned paths this lane may
not touch. No `finance/consolidation` or `finance_consolidation.rs`
paths appear in the fmt diff.

## Hard-rule conformance

- No `|| true`, no skipped DB suites, no regenerated goldens, no empty
  handlers, no deleted assertions, no sleeps.
- No implicit globally consistent snapshot — the manifest IS the
  cutoff disclosure (per-source `book_version` + `head_journal_seq` +
  `observed_at` + status).
- No subsidiary-ledger writes — proven byte-identical +
  `to_regclass` absence.
- No hand-matched eliminations — matching keys are E05
  `(entity_id, correlation_id)` operation ids; rules must be REVIEWED
  by a different principal.
- Money stays `render::format_money` / NUMERIC(28,4) — no floats.
- Lock ordering: source reads are short committed transactions BEFORE
  the group-plane `uow` write (ADR-07); no cross-plane locks are ever
  held.
- Only allowed paths touched:
  `src/finance/consolidation/`,
  `tests-container/tests/finance_consolidation.rs`,
  `docs/finance-os/proposals/E06/` — `git status` confirms.
