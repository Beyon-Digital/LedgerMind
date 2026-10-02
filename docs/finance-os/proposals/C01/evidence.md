# C01 evidence — parties, roles, catalog, terms, beneficiary revisions

Worker lane `commercial` / resource `commercial-master-data` / branch
`devin/c01-master-data` off `finance-os/integration`.

## Gates run (from `apps/core`, `CARGO_INCREMENTAL=0`, one cargo process at a time)

| Command | Result |
|---|---|
| `cargo test` (default suite) | **160 passed / 0 failed / 0 ignored** across 7 binaries — unchanged from the P11 baseline (the module is not yet wired into `lib.rs`; it compiles only inside the `#[path]`-include shim) |
| `cargo test --manifest-path tests-container/Cargo.toml` | **200 passed / 0 failed / 0 ignored** across 28 binaries — every suite incl. `finance_parties` 12, `schema_diff`, `reads`, `perf_bench`, `db_routing` |
| `cargo clippy --all-targets -- -D warnings` | clean |
| `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | clean |

`SKIP_DOCKER_TESTS` was unset; Docker Server 29.7.2; the container
suite ran against `postgres:11-alpine` via testcontainers (image
present locally).

`finance_parties` breakdown (all 12):
`party_multi_role_lifecycle`, `party_update_version_conflict`,
`legacy_contact_map_resolves_forever`,
`import_never_merges_duplicate_names`,
`import_preserves_contact_identity`,
`beneficiary_revision_chain_is_append_only`,
`bank_detail_change_invalidates_pending_approval`,
`beneficiary_retire_invalidates_too`,
`concurrent_party_updates_serialize`,
`catalog_terms_and_account_roles`, `writes_require_party_write`,
`commands_replay_via_receipt`. No sleeps anywhere — concurrency proofs
use the P02 `RaceGate` barrier.

## What the suite proves (all on real Postgres via the P02 harness)

`tests-container/tests/finance_parties.rs` — 12 `#[tokio::test]`
integration cases. Table contents are asserted through SQL, not mocks.
The module is consumed exactly the way prior lanes verified unwired
modules: `#[path]`-include + `core_lib::finance::*` crate-path shims, so
the same code ships untouched once the controller adds
`pub mod commercial;`.

- **Multi-role party lifecycle**: one `parties` row carries live
  `CUSTOMER` + `VENDOR` + `PAYEE` roles simultaneously; closing a role
  appends `closed_at`/`closed_command_id` through
  `commercial_role_guard` and the same role re-opens as a NEW row —
  history is never rewritten.
- **Version conflict**: `update_party` with a stale
  `expected_version` is denied `VERSION_CONFLICT` and the row's
  `row_version` does not advance.
- **Contact ids resolve forever**: `legacy_contact_map` binds the
  pre-existing `contacts.id` to a `party_id`; the map row cannot be
  updated or deleted (append-only trigger) and `resolve` returns the
  same party across later imports and re-maps.
- **No auto-merge**: importing two same-display-name contacts creates
  two DISTINCT parties plus exactly one `party-duplicate:*` WorkItem on
  the `master-data` queue (`reason_code = 'duplicate_suspect'`, actions
  `review`/`dismiss`) — and the second import still gets its own
  `legacy_contact_map` row, so its original identity is preserved.
- **Beneficiary revision chain**: register → revise → retire appends
  `beneficiary_revisions` rows 1,2,3 (UNIQUE beneficiary+revision) with
  `changed_fields`, `previous_detail_hash`/`detail_hash` linkage and
  actor/command cites; the detail row's `current_revision` steps by
  exactly +1 under `commercial_beneficiary_guard`.
- **Bank-detail change invalidates pending approvals**: a payment
  approval bound to `beneficiary_revision = 1` stays REQUESTED but is
  un-consumable after revision 2 lands — `verify_binding` fail-closes
  `APPROVAL_STALE`/`beneficiary_moved` at execution; the emission side
  resolves the approver's queue items
  (`resolution = 'beneficiary_moved'`) and raises a
  `payment-reapproval:{approval_id}:2` WorkItem on the `payments`
  queue. Approval rows themselves are never edited by this module.
  Retiring (not just revising) a beneficiary invalidates identically.
- **Concurrent party writes linearize**: two lanes racing
  `update_party` on the same `expected_version` via `RaceGate` produce
  exactly one `Committed` + one `VERSION_CONFLICT` — the `FOR UPDATE`
  row lock serializes, no partial state.
- **Catalog/terms/account-roles**: `payment_terms`, `units_of_measure`,
  `catalog_items`, `prices` upserts are idempotent
  (`ON CONFLICT DO UPDATE` on natural keys); `account_role_mappings`
  resolves an explicit `account_role → chart_of_accounts.id` per book
  with `currency IS NULL` as the wildcard default — no name heuristics.
- **Authority**: an `EXTERNAL_AUDITOR` principal (PARTY_READ, no
  PARTY_WRITE) is denied `FORBIDDEN` on every write op while reads
  succeed.
- **Receipts/replay**: every write went through `uow::execute` —
  re-issuing the same command id replays the recorded `Execution`
  (receipt + effects) without re-writing tables.

## Known caveat (same as P05–P11)

`finance_parties.rs` — like every `tests-container` suite for an
unwired lane — will not compile against `core_lib::finance::commercial`
paths until the controller lands registration.md §1 (`pub mod
commercial;` in `finance/mod.rs`). The `#[path]`-include shim compiles
the identical file bytes today; the wiring line only changes which crate
name appears in `use` paths.
