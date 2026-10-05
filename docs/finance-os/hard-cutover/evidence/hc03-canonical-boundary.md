# HC03 — Canonical event/projection boundary and historical replay

Integrated on `finance-os-hard-cutover/integration`. One command registry now
decides what each committed event may project, on which lane; normal callers
enter through typed finance commands; reports and balances read the canonical
book-scoped store on activated tenants with no legacy fallback.

## The dispatch registry — `src/ledger/dispatch.rs`

New module: the single mapping from `command_type` to per-lane
`CommandDisposition { legacy, canonical }` where each lane is one of
`Projector(ProjectorKind::JournalEntry|AccountUpsert)`, `External`, `Marker`,
`Unsupported`.

| command_type | legacy lane | canonical lane | rationale |
|---|---|---|---|
| `BOOK_JOURNAL_ENTRY` | `Projector(JournalEntry)` | `External` | legacy commit projects `projected_ledger_entries`; canonical posting kernel owns journal creation + book projections itself |
| `ACCOUNT_UPSERT` | `Projector(AccountUpsert)` | `Projector(AccountUpsert)` | `chart_of_accounts` is the canonical account master (still referenced by finance FKs) — not a legacy projection; the upsert write runs on both lanes |
| `SECONDARY_BOOK_JOURNAL_ENTRY` | `Unsupported` | `External` | secondary-book posting exists only in the canonical dispatcher (`books::legs`) |
| `RECONCILIATION_OVERRIDE` | `Marker` | `Marker` | recorded verbatim on both lanes; no projection either way |
| `LEDGER_SEED` | `Marker` | `Marker` | historical seed marker — appends, no projection |
| anything else | — | — | **rejected before append** (`unmapped_command_type:<t>`) |

`ledger::command::commit` step 1.5 resolves the disposition once (fenced by
the HC02 step-0 activation probe): unmapped types fail
`EXECUTION_CODE_VALIDATION_ERROR:unmapped_command_type:<t>` **before** any
append or head read — recorded-but-unprojected success is gone; a mapped type
arriving on the wrong lane fails `unsupported_command_lane:<t>:<lane>`.
Step 4's projection arm is now a match on the resolved lane — the legacy
journal projector runs only where the registry says it may. Every appended
event stamps `metadata.runtime = "canonical" | "legacy"` — the provenance tag
versioned replay/migration decoders read.

## One canonical write path — `src/accounting/canonical.rs`

New module (~330 LOC) consolidating the lane boundary:

- `scope(tx)` — inside a tenant tx, probes `legal_entity_profile
  .migration_state = 'ACTIVE'`; returns `LaneScope::Legacy` or
  `LaneScope::Canonical { entity_id, book_id }` (book_id = the ACTIVE PRIMARY
  book, `None` when the profile activated but no book exists yet — reads then
  return the empty canonical truth, never a legacy table).
- `balance_expr(book_id, alias)` / `ledger_from(book_id)` — the canonical
  SQL fragments every read site shares: balance = `SUM(debit-credit)` over
  `book_journal_lines` on the bound book; ledger rows =
  `book_journal_lines e JOIN book_journals j ON j.id = e.journal_id`
  (`j.description` replaces the legacy denormalized line description;
  `e.journal_id` = legacy `journal_entry_id`).
- `post_wire_journal(registry, ctx, channel, payload, idempotency_key)` —
  the activated-tenant journal path: tenant-tx scope probe → entity +
  primary book pinned into `RequestSelection` → channel adapter resolve
  (`resolve_rest`/`resolve_graphql`/`resolve_mcp`; Local/Worker submits
  arrive via the copilot gate and bind REST-class user-principal claims —
  channel fidelity lands with HC06's copilot rework) →
  `wire_to_posting` (legacy wire payload → typed `JournalPosting`;
  `account_name`/`type` hints dropped — the canonical account master owns
  identity — `tax` objects pass through verbatim to `tax_snapshot`) →
  `claim_binding` + `mint_claim` (LM-PAR-02) → `posting::post_journal` →
  `execution_outcome` maps `Execution::Committed|Replay` back onto
  `CommitOutcome` (`deduplicated` on Replay, `dynamic_version` =
  `committed_version`), preserving the perimeter contract.

Callers routed: REST `post_journal_entry` + `tax::post_taxed_entry`
(idempotency `legacy:<aggregate>`), GraphQL `book_manual_journal_entry`
(same), copilot `bookManualJournalEntry`/`postTaxedEntry`
(`copilot:<execution_id|aggregate>`), GraphQL `override_ai_reconciliation`
(marker, flag follows activation). `books::bridge` + `books::legs` already
commit `canonical_runtime = true`.

## Reads — canonical book-scoped, no legacy fallback

All accounting read paths resolve the lane once per tenant tx and mirror
SQL per lane: `list_accounts`, `list_accounts_by_numbers`, `get_account`,
`trial_balance`, `balance_sheet`, `income_statement`, `general_ledger`,
`ledger_page`, `account_ledger_page`, `overview` (aggregates, money-flow,
buckets, recent-activity feed), plus GraphQL `get_account_balances` /
`get_transaction_ledger`, `tax::service::tax_report` (canonical decodes
`tax_snapshot` — `code/component/direction/base_amount/line_seq/
registration_id` + the nonzero amount leg — byte-equivalent to
`tax_postings`), and the workspace base-currency race lock (locks
`book_journal_lines` vs `projected_ledger_entries` per lane).

Chart seed consolidation: the single `accounting::seed_starter_chart`
primitive commits `ACCOUNT_UPSERT` events for the starter chart inside the
provisioning transaction — both `workspaces::provision` and
`identity::seed::seed_tenant_context` call it (previously two raw INSERT
copies). Deterministic per-(tenant, account_number) stream ids via
`account_stream_id_for_tenant` mean seeds and user-created upserts share
one event stream and re-provision is idempotent.

## Replay and identity (HC-T05/T09)

- `metadata.runtime` distinguishes canonical- from legacy-appended history;
  `execution_id`-anchored dedupe (`idx_events_execution_id`) and the
  idempotency-key → `command_receipts` replay path are unchanged — a retried
  canonical post returns `Execution::Replay` with the stored receipt
  byte-stable, no second journal (proven in `finance_posting::
  replay_is_byte_stable_and_writes_nothing` + `activated_tenant_posts_
  and_reads_canonical`'s replay arm).
- `expected_version` validation, `OUTCOME_UNKNOWN` handling, and the
  aggregate-version unique constraint are untouched — retry/uncertain-commit
  identity is preserved exactly.
- Legacy-committed `BOOK_JOURNAL_ENTRY` events stay decodable:
  `apply_journal_entry` remains the decoder for `runtime = 'legacy'` history;
  it is never mounted as a normal writer on the canonical lane.
  `finance/migration/*` stays the controlled upgrade path.

## Tests

`tests-container/tests/finance_posting.rs`:

- `legacy_bridge_projection_parity` rewritten for the lane split — asserts
  the kernel post's `book_journal_lines` rows equal the legacy projector's
  `projected_ledger_entries` semantically (accounts, amounts, description),
  canonical writes zero legacy rows, `metadata.runtime` tagged correctly on
  both, per-account balances agree, and `tax_snapshot` decodes to the same
  rows as `tax_postings`.
- `unmapped_command_type_rejects_at_commit` — unknown type fails
  `unmapped_command_type:*` with zero appended events.
- `wrong_lane_command_type_rejects_at_commit` —
  `SECONDARY_BOOK_JOURNAL_ENTRY` on the legacy lane fails
  `unsupported_command_lane:*`.
- `activated_tenant_posts_and_reads_canonical` — `migration_state='ACTIVE'`
  flips the tenant: `post_journal_entry` lands canonical lines (zero
  `projected_ledger_entries`), `list_accounts`/`trial_balance` read
  book-derived balances, kernel replay returns identical receipts with no
  new rows.
- `post_journal_commits_event_and_book_projections` +
  `concurrent_posts_to_same_book_commit` updated — assert the canonical
  contract (book lines written, legacy `current_balance`/`ple` untouched).

## Commands + counts

See `hc03-container-suite.log`. The full counted suite ran with
`--min-executed 500 --max-ignored 0` over
`cargo test --locked --manifest-path tests-container/Cargo.toml`;
`cargo test` default suite (173 tests) and `clippy --all-targets
-D warnings` on both manifests are clean.

## Known scope boundaries

- Canonical posting requires accounts to exist (no auto-create) — activated
  tenants must have migrated charts; posts to unknown numbers fail
  `account_unresolved` (§6.6 semantics).
- Activated tenant without an ACTIVE PRIMARY book: writes fail
  `canonical_book_unresolved`; reads serve the empty canonical truth.
- `chart_of_accounts.current_balance` stays written on the legacy lane only
  (HC11 drops the column/legacy tables after migration completes).
