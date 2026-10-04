# X03 temporal — temporal report snapshots, commit-aware manifests, source lineage

Worker lane `temporal` / resource `temporal-reporting` / branch
`devin/x03-temporal` off `finance-os/integration`.

## Gates run (from `apps/core`, `CARGO_INCREMENTAL=0`, one cargo process at a time)

| Command | Result |
|---|---|
| `cargo test` (default suite) | **196 passed / 0 failed / 0 ignored** (126 lib + 25 `finance_context_values` + 7 `finance_document_math` + 27 `finance_match_math` + 5 `finance_properties` + 1 `finance_receivables_shim` + 2 `golden_parity` + 3 `workspaces`) |
| `cargo test --manifest-path tests-container/Cargo.toml` | **495 passed / 0 failed / 0 ignored** — every suite incl. `schema_diff`, `reads`, `perf_bench`, `db_routing` |
| `cargo test --manifest-path tests-container/Cargo.toml --test finance_temporal` | **10 passed / 0 failed / 0 skipped** (all Docker-backed, real Postgres 11-alpine) |
| `cargo clippy --all-targets -- -D warnings` | **clean (0 warnings)** |
| `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | **clean (0 warnings)** |
| `cargo fmt --check` | **clean** |

`docker info`: OK (Server 29.7.2); no suite skipped. `SKIP_DOCKER_TESTS`
unset — the `skip()` gate never fired; every temporal test executed
against a real testcontainers Postgres 11-alpine database.

## What the suite proves (all on real Postgres via the P02 harness)

`tests-container/tests/finance_temporal.rs` — 10 `#[tokio::test]`
integration cases. Table contents are asserted through SQL and through
the public `service::*` surface, not mocks.

- **Two clocks orthogonality**
  (`backdated_posting_changes_accounting_view_only`,
  `postdated_posting_is_the_recorded_only_mirror`): a journal posted
  with `accounting_date` below the window and `head_seq` above the
  pinned vector appears in a fresh "as accounted for" read (window
  totals move) yet is absent from every manifest-pinned read (opening
  balances identical) — and the mirror direction (post-dated: high
  accounting date, low recorded head) holds symmetrically.

- **Consistent paged browsing under a concurrent backdate**
  (`paged_snapshot_consistent_under_concurrent_backdate`): page 1
  minted, a backdated posting commits while page 2 is in flight
  (`RaceGate` interleave, no sleeps), page 2 lands — the paged union is
  byte-identical to a fresh unpaged read pinned to the same manifest,
  every page carries the identical `recorded_heads` vector, and a
  `journal_lines` walk after the commit contains zero rows of the
  backdated journal (its `head_seq` is above the heads vector). Same
  manifest = same picture.

- **Commit-aware manifest**
  (`manifest_records_cutoffs_versions_and_dedupes`): the manifest row
  records entity, book set (code/kind/lifecycle/version), distinct
  currencies, `legal_entity_profile` policy versions
  (functional_currency/profile_version/country_pack_version/entity_version),
  `posting/v1` + `temporal/v1` projection versions, `window_from` +
  `accounting_cutoff` (accounting clock) + `recorded_at` +
  `recorded_heads` + `pg_snapshot` (recorded clock), and coverage — all
  proven against the stored JSONB row. Re-capturing identical facts
  returns the same `manifest_id` with `deduplicated: true` and inserts
  no second row (content-identity dedupe).

- **Source lineage**
  (`lineage_drilldown_resolves_figure_to_source`): figure → journal
  lines → journal → command receipt (`state: SUCCEEDED`,
  `operation: journal.post`) → command effects → source event →
  evidence edge (P09 `assert_link`, `JOURNAL_ENTRY` target) →
  `provenance: POSTED`; line-scoped figures resolve to the same
  journal. Every absence marker is explicit `present: false`.

- **Honest legacy boundaries**
  (`legacy_unknown_sources_are_marked_not_invented`): a planted journal
  (no receipt/event/migration row) reports `provenance: UNKNOWN` with
  all-zero lineage — nothing reconstructed. After a `MAPPED`
  `migration_event_map` row lands it upgrades to `BACKFILLED`.
  `NEEDS_REVIEW` + `UNSUPPORTED` dispositions surface in coverage as
  `PARTIAL_HISTORY` with `unresolved: 2`; a manifest+account figure
  with no matching rows returns an honest empty result.

- **Immutability + read-only**
  (`manifests_are_immutable_and_reads_write_nothing`): UPDATE and
  DELETE on `temporal_snapshot_manifests` are trigger-rejected;
  `snapshot_financial_state` before/after proves every read surface
  (account_activity, journal_lines, lineage, coverage, manifest
  get/list) writes nothing to `book_journal*`, `command_receipts`,
  `command_effects`, or `outbox`.

- **Cursor/token hardening**
  (`snapshot_tokens_reject_forgery_and_drift`): tampered b64url →
  FORBIDDEN; cursor minted for `account_activity` replayed against
  `journal_lines` → FORBIDDEN (`cursor_incompatible:report`); filter
  drift → FORBIDDEN; a cursor minted under a *foreign entity* (second
  fully-wired tenant) → FORBIDDEN; non-negative `head` bounds and a
  64-book cap enforced at decode.

- **Capability gates**
  (`capability_gates_hold_on_every_surface`): DATA_ENTRY +
  `ledger:read` may `capture_snapshot` (has `report:export`) but is
  denied every read surface (`audit:read` absent → FORBIDDEN);
  EXTERNAL_AUDITOR holds both; zero-scope membership resolves to zero
  capabilities.

- **Spec validation fail-closed**
  (`spec_validation_fails_closed`): inverted window → FORBIDDEN;
  `report_kind` charset violation → FORBIDDEN; page limit out of range
  → FORBIDDEN; a manifest whose `books` list names a book outside the
  caller's scope → FORBIDDEN; a `book_id` spec mismatching the bound
  book → `book_scope_mismatch` FORBIDDEN.

## Database / toolchain versions

- PostgreSQL 11-alpine (`postgres:11-alpine` testcontainers-modules 0.12.1 default image; `docker info`
  Server 29.7.2).
- Rust toolchain: whatever `rustup show` reports on this box;
  `CARGO_INCREMENTAL=0` throughout; shared `target/` untouched.
- One cargo process at a time; `SKIP_DOCKER_TESTS` unset.

## Files

- `apps/core/src/finance/temporal/` — `mod`, `types`, `service`,
  `report`, `manifest`, `cutoff`, `coverage`, `lineage`, `digest`,
  `error`, `rowutil`, `ddl` + `migrations/tenant.sql` (~2.9k lines).
- `apps/core/tests-container/tests/finance_temporal.rs` — shim +
  `#[path]` include + 10 proofs (~1.6k lines).
- `docs/finance-os/proposals/X03/` — this file, `registration.md`,
  `contract-impact.md`, `migrations/`.
