# K01 evidence — bank accounts, staged parsers, deduped imports

Worker lane `banking` / resource `banking-import` / branch
`devin/k01-bank-import` off `finance-os/integration`.

## Gates run (from `apps/core`, `CARGO_INCREMENTAL=0`, one cargo process at a time)

| Command | Result |
|---|---|
| `cargo test` (default suite) | **160 passed / 0 failed / 0 ignored** across 7 binaries — unchanged from the P12 baseline (the module is not yet wired into `lib.rs`; it compiles only inside the `#[path]`-include shim) |
| `cargo test --manifest-path tests-container/Cargo.toml` | **214 passed / 0 failed / 0 ignored** across 29 binaries — every suite incl. `finance_bank_import` 14, `schema_diff`, `reads`, `perf_bench`, `db_routing` |
| `cargo clippy --all-targets -- -D warnings` | clean |
| `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | clean |

`SKIP_DOCKER_TESTS` was unset; Docker Server 29.7.2; the container
suite ran against `postgres:11-alpine` via testcontainers (image
present locally).

`finance_bank_import` breakdown (all 14):
`banking_commands_require_bank_import_capability`,
`bank_account_open_replays_and_conflicts`,
`closed_account_rejects_imports`,
`staged_parse_commit_are_separate_phases`,
`reimport_same_source_does_not_duplicate`,
`commit_replay_and_claim_dedupe`,
`csv_and_ofx_parse_equivalent_statement`,
`qfx_and_ofx_xml_variants_parse`,
`malformed_rows_surface_and_import_continues`,
`all_malformed_import_completes_with_zero_lines`,
`ambiguous_equal_value_rows_preserved`,
`import_commit_never_posts`,
`stage_payload_is_bounded_and_content_hashed`,
`concurrent_imports_of_same_source_linearize`.
No sleeps anywhere — concurrency proofs use the P02 `RaceGate`
barrier.

## What the suite proves (all on real Postgres via the P02 harness)

`tests-container/tests/finance_bank_import.rs` — 14 `#[tokio::test]`
integration cases. Table contents are asserted through SQL, not mocks.
The module is consumed exactly the way prior lanes verified unwired
modules: `#[path]`-include + `core_lib::finance::*` crate-path shims,
so the same code ships untouched once the controller adds
`pub mod banking;`.

- **Capability gate**: every banking op
  (`banking.account.{open,update}`, `banking.import.{stage,parse,commit}`)
  is denied `FORBIDDEN`/`capability:bank:import` for a principal
  without `bank:import` — `uow::execute` does not check, the lane
  does.
- **Account open replays and conflicts**: same
  `(entity, account_key)` + same material → same `bank_account_id`
  (claim dedupe); same key + different material →
  `IDEMPOTENCY_CONFLICT`; a CLOSED account refuses every new import
  stage (`FORBIDDEN`/`account_closed`) and cannot reopen
  (`account_reopen` denied at the service, `account_reopen_violation`
  at the trigger).
- **Staged-parse vs commit separation**: `stage_import` + `parse_import`
  write `bank_imports`/`bank_import_rows` only — zero
  `bank_statement_lines` until `commit_import` runs; a commit attempt
  on a `STAGED` import is denied `FORBIDDEN`/`import_not_parsed`.
- **Re-import idempotency**: staging the identical source bytes twice
  resolves to ONE `bank_imports` row (`UNIQUE(entity,account,
  source_sha256)` claim); the second stage reports
  `deduplicated: true` and replays the evidence/job pairing — no
  second import, no second job, line count unchanged.
- **Commit claim dedupe**: committing the same import under a fresh
  command key inserts zero new lines — every staged row's
  `ON CONFLICT (entity_id, source_row_key) DO NOTHING` claim is
  already taken; replaying the SAME key replays the recorded receipt.
- **CSV+OFX equivalence**: the same logical statement (3 rows: credit,
  debit, credit) expressed as CSV with an explicit mapping and as OFX
  SGML yields staged rows with identical normalized values and
  identical `line_fingerprint`s — so the OFX import of the same
  statement dedupes onto the CSV import's lines (provider refs
  cross-file claim).
- **QFX/XML variants**: OFX SGML (unclosed tags), QFX (same grammar,
  different headers), and OFX XML (closed tags) all parse through the
  same adapter; currency comes from `<CURDEF>`, sign from `TRNAMT`'s
  own sign, and `<TRNTYPE>` conflicts land in `assumptions` (never
  silently resolved).
- **Malformed rows surface, import continues**: a 4-row file with a
  bad date and a bad amount commits the 2 good rows while both bad
  rows stay `MALFORMED` with `parse_error` + bounded `raw`; each gets
  a deduped `bank.import.row_malformed` WorkItem; the import's
  `stats` records `parsed=2, malformed=2`; the unmapped `Unused`
  column is visible in `unmapped_fields` + `unmapped_column:Unused`
  assumption. An all-malformed file still completes
  (`status=COMMITTED`) with zero lines.
- **Ambiguous equal-value rows preserved**: two imports carrying the
  same date+amount+currency+direction under DIFFERENT provenance
  produce TWO `bank_statement_lines` rows (nothing merged or
  deleted), both flagged `ambiguous=TRUE`, plus exactly ONE
  `bank.line.ambiguous` WorkItem listing both `line_ids` — the
  fingerprint group, not the new row alone, is flagged.
- **Commit never posts**: a fully driven import leaves
  `book_journals` empty and all lines `recon_status='QUEUED'` —
  matching/posting is K02/K03.
- **Payload bounds**: stage rejects empty content and content >4MiB;
  the staged file's bytes live only in `bank_imports.content` +
  the evidence record — the command `result` stays small
  (`<4KiB`, asserted) regardless of file size; staged-row `raw`
  is capped at 16KiB with a `{"truncated":true,"bytes":N}` marker.
- **Concurrent imports linearize**: two lanes staging the same
  account+source bytes through `RaceGate` produce exactly ONE
  `bank_imports` row and one job — the UNIQUE claim serializes;
  the loser replays deduped, no partial state.
- **Receipts/replay**: every op went through `uow::execute` —
  re-issuing the same command id replays the recorded `Execution`
  (receipt + effects) without re-writing tables.
- **Provenance**: `objects::record` binds the raw bytes +
  parser identity to an evidence object (`document_type =
  'BANK_STATEMENT'`, `origin_channel = BatchImport`, bucket
  `bank-imports`, `checksum_sha256 = source_sha256`) cited by
  `bank_imports.evidence_id`.

## Known caveat (same as P05–P11/C01)

`finance_bank_import.rs` — like every `tests-container` suite for an
unwired lane — will not compile against
`core_lib::finance::banking` paths until the controller lands
registration.md §1 (`pub mod banking;` in `finance/mod.rs`). The
`#[path]`-include shim compiles the identical file bytes today; the
wiring line only changes which crate name appears in `use` paths.
