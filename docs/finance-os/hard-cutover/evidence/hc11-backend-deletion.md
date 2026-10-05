# HC11-A evidence — backend legacy deletion (Rust side of the retirement manifest)

Lane `HC11-A`. Deletes the legacy financial runtime writers, routes, and
projectors per ADR-0010 + `docs/finance-os/hard-cutover/retirement-manifest.json`
on `Beyon-Digital/LedgerMind` (branch `finance-os-hard-cutover/hc11a-backend-deletion`,
base `finance-os-hard-cutover/integration` tip `0c6e028`).

The canonical writers are `finance::commands::uow` (journal.post pipeline →
`book_journals`/`book_journal_lines`), `finance::accounts::service`, and the
copilot Act gate (`command_gate → act_gate → submit_journal`). The migration
tool (`finance/migration`) remains the only consumer of legacy row readers and
historical decoders; `projected_ledger_entries`, `tax_postings`, and
`chart_of_accounts.current_balance` are frozen write surfaces (tables and
columns kept — no DDL dropped).

## Retirement-manifest dispositions

| RM | Surface | Disposition | Evidence |
|---|---|---|---|
| RM-01 | `accounting::service::post_journal_entry` + `POST /api/v1/journal-entries` | DELETED | Symbol gone (`src/accounting/service.rs`); handler + mount removed (`src/api/mod.rs`). Canonical path: `journal.post` via `/api/v2/finance`. Assertions ported → commands/reads/copilot suites (below). |
| RM-02 | `accounting::service::upsert_account` + `ledger::projections::apply_account_upsert` | DELETED | `projections.rs` is now event-type constants only; `upsert_account` replaced by `accounting::insert_chart_account`/`insert_chart_account_scoped` (same 3 denials in same order, same deterministic `{tenant}:{number}` SHA-256→v5 id, `INSERT … ON CONFLICT DO NOTHING`). Canonical `finance::accounts::service::upsert_account` is the v2 writer and is unchanged. |
| RM-03 | `ledger::projections::apply_journal_entry` | DELETED | Runtime projector removed entirely. Migration-side readers/decoders live inside `finance/migration` (tool-scoped, not reachable as runtime write paths). Event history untouched — append-only `events` inserts remain the only `ledger::commit` effect. |
| RM-04 | `projected_ledger_entries` runtime writes | FROZEN-WRITE | Table kept (migrator + legacy-lane reads + parity fixtures read it). Zero runtime writers remain: `grep "INSERT INTO projected_ledger_entries" src/` → only `src/finance/migration/postcheck.rs` (the tool's rehearsal write). |
| RM-05 | `chart_of_accounts.current_balance` writes | FROZEN-WRITE | Column kept; accumulator/upsert semantics gone with the ACCOUNT_UPSERT commit path. `chart_of_accounts` rows now insert `is_active` only (no balance writes) — `insert_chart_account` (`service.rs:~165`); reads on the legacy lane still select the frozen column. |
| RM-06 | `tax_postings` runtime writes | FROZEN-WRITE | Table kept; zero runtime writers (`tax/service.rs` post_taxed_entry deleted; canonical tax attribution lives in `book_journal_lines.tax_snapshot`). Only `finance/migration` reads it. |
| RM-07 | `copilot::command_gate::submit` legacy ledger arm | DELETED | Journal actions (`bookManualJournalEntry`→`submit_journal_entry`, `postTaxedEntry`→`post_taxed_entry`) forward to `act_gate::submit_journal` unconditionally (`command_gate.rs:~260-272`); `marker_command_type` maps only `overrideAiReconciliation` → `RECONCILIATION_OVERRIDE`. |
| RM-08 | GraphQL `bookManualJournalEntry` | DELETED | Resolver + `JournalEntryInput`/`JournalLineInput`/`TransactionStatus` usage removed (`src/graphql/mod.rs`, `src/graphql/types.rs`); golden `sdl.txt` updated (not skipped). `TransactionStatus` type kept — still returned by `copilotAcceptSuggestion`. |
| RM-09 | GraphQL `getAccountBalances`, `getTransactionLedger` | DELETED | Resolvers + `AccountBalance`/`LedgerResult`/`LedgerEntry` types removed; guard table entries removed (whole `REQUIRED_SCOPES` table deleted — per-field `#[graphql(guard=…)]` annotations are the live mechanism). Golden SDL + request fixtures ported to surviving fields. |
| RM-11 | `ledger::command::commit` BOOK_JOURNAL_ENTRY dispatch + legacy commit arm | DELETED | `CommitCommand.canonical_runtime` field removed; Step-0 fence + Step-4 projector removed; `dispatch::registered` now whitelists `BOOK_JOURNAL_ENTRY`/`SECONDARY_BOOK_JOURNAL_ENTRY`/`RECONCILIATION_OVERRIDE` (commit still appends `events` rows for kernel handler use); `metadata.runtime='canonical'` unconditional — correct under the migration fence on RETIRED tenants. `commands::uow` is the only journal writer. |
| RM-13 | `/api/v1` financial REST routes | DELETED | All financial handlers + mounts removed (`accounts`, `accounts/{n}`, `contacts` (+children), `journal-entries`, `reports/*`, `ledger/*`, `overview`, `tax/*`). Preserved verbatim: `/api/v1/copilot/*` delegates, `/api/v1/media*` incl. `{id}/extract`, `/api/v1/local/*` (local binary mounts), `/health`. `contacts.rs` module deleted (`lib.rs` export removed). |
| RM-19 | `/api/v1/contacts` surface | DELETED | Routes + module gone; `contacts` TABLES untouched (still read by the migration tool + commercial master-data `contact_map`). Canonical replacement: `commercial.contacts.import` via `/api/v2/finance`. |
| RM-21 | `posting::bridge` dual-write internals | DELETED | `legacy_payload()`, the legacy `insert_journal` loop, and per-account `resolve_account` are gone. Bridge internals are canonical-only: bulk `resolve_accounts` (`WHERE account_number = ANY`, HC09), `rows::insert_journal`/`insert_journal_lines` to `book_journals`/`book_journal_lines`; public boundary `posting::bridge::run` unchanged for the kernel. |

## Caller scan (must be zero live callers — verified post-build)

| Removed symbol/route | `rg` result |
|---|---|
| `accounting::service::post_journal_entry` | 0 |
| `accounting::service::upsert_account` | 0 (canonical `finance::accounts::service::upsert_account` remains — different symbol) |
| `ledger::projections::apply_journal_entry` / `apply_account_upsert` | 0 |
| `ledger::dispatch::dispatch`, `DispatchOutcome` | 0 |
| `CommitCommand.canonical_runtime` | 0 |
| `REQUIRED_SCOPES` (graphql guards table) | 0 |
| `crate::contacts`, `list_contacts`, `create_contact` (v1 REST) | 0 |
| v1 handlers (`list_accounts`, `get_account`, `trial_balance`, `income_statement`, `balance_sheet`, `general_ledger`, `account_ledger_page`, `ledger_page`, `overview`, `compute_tax`, `post_taxed_entry`, `tax_report`, `list_tax_packs`, `resolve_tax`, tax code CRUD) | 0 in `src/api/` (copilot tool names of the same verbs remain — different namespace) |
| GraphQL `bookManualJournalEntry`/`getAccountBalances`/`getTransactionLedger` + `JournalEntryInput`/`JournalLineInput`/`AccountBalance`/`LedgerResult`/`LedgerEntry` | 0 outside historical doc comments |
| `/api/v1/{accounts,contacts,journal-entries,reports,ledger,overview,tax}` in tests | 0 |
| `legacy_payload` | 0 |
| `src/contacts.rs` | file deleted; `mod contacts` removed from `lib.rs` |

Note on frozen-table INSERTs in tests: fixture-only history seeds
(`reads_integration`, `perf_bench`, `finance_posting` fx_b,
`v2_operator_surface`, `cutover_rehearsal`, `finance_migration`) insert
`projected_ledger_entries`/`tax_postings`/`current_balance` rows directly to
stage pre-migration history — byte-shape identical to what the migrator reads.
No test calls a runtime writer; the frozen surfaces assert `=0` after every
canonical write.

## Ported / lost assertions

| Original assertion | Disposition |
|---|---|
| `commands_integration.rs` (v1-era commit/projector proofs) | REWRITTEN: `overrideAiReconciliation` GraphQL e2e (`invoice:approve` scope → success → event v1, `event_type=RECONCILIATION_OVERRIDE`, payload verbatim, `metadata->>'runtime'='canonical'`); frozen-surface zero-counts on all three tables; optimistic-concurrency via `RECONCILIATION_OVERRIDE` commit (v1 then stale-version conflict); atomicity via malformed-payload rollback. |
| `reads_integration.rs` | REWRITTEN service-level: `list_accounts` exact-money balances (`1200.5000`, `-318204.1000`); `ledger_page` newest-first keyset + walk + manufactured-exhausted-cursor empty page + malformed-cursor → `AccountingError::Validation`; `account_ledger_page` 610+2000-row seeds, opening/running balances, `Some(99999)`→500 clamp; EXPLAIN index asserts on `idx_ledger_account_posted_id` unchanged. |
| `contacts_integration.rs` | DELETED (v1 REST surface gone); canonical coverage already exists — `finance_parties.rs::{import_never_merges_duplicate_names, import_preserves_contact_identity}` prove the replacement `contact_map`/`import_batch` path. No assertion lost. |
| `infrastructure_gate.rs` | Probes repointed to surviving mounts: `/api/v1/media/stats` (401 anonymous + scoped-401 + CORS preflight), GraphQL probe `{ copilotSuggestions(tenantId) { id suggestionType } }`. Contract assertions (CORS verbatim allowlist, no-HTTP-401-on-GraphQL) unchanged. |
| Golden parity `graphql/` fixtures (8: no_token ×3, tenant_mismatch, no_scopes, negative limit/offset, journal no_token + scope_denied) | PORTED 1:1 onto surviving fields: `copilotSuggestions` (no_token, tenant_mismatch), `getPrivateDocumentUrl` (no_scopes→FORBIDDEN ledger:read, no_token), `copilotAutomations` (no_token), `overrideAiReconciliation` (no_token, scope_denied→FORBIDDEN invoice:approve), `copilotChatSession` scalar-coercion error (ports the input-validation pinning; `BAD_USER_INPUT`/`"-negative"` asserts now covered at service level by `reads_integration` malformed-cursor + `encode_keyset` exhaustion). GET-probe (`golden_parity.rs`) repointed `getAccountBalances`→`getPrivateDocumentUrl`. `sdl.txt` updated — SDL still pinned byte-for-byte. |
| `copilot_runs.rs` journal tests | `stranded_gate_effect_retries_exactly_once` now runs on an ACTIVATED fixture (new `activate` helper: identity map + PRIMARY book + OPEN 2026-01 period + catalog memberships + chart) — proves the canonical dispatch writes exactly one journal pair (`book_journal_lines` = 2) exactly once. The two `gate_domain_rejection_*`/`recovered_gate_rejection_*` tests keep identical settle-contract asserts on a non-activated fixture — act_gate's post-dispatch `tenant_not_activated` maps to `failed` + `error.code="domain_rejected"` exactly like the retired projection rejection. `committed_receipt_replays_lost_settle`/`stranded_internal_*`/`claim_then_cancel_*` unchanged (receipt/replay paths don't re-invoke). `upsert_account` seeds → `insert_chart_account_scoped` (×3). `projected_ledger_entries`=0 asserts retained as frozen-surface checks where meaningful. |
| `copilot_evals.rs` | `act_stages_journal_proposal`: staged-but-undispatched assert retargeted `projected_ledger_entries`→`book_journal_lines` (the canonical write target); seeds → `insert_chart_account_scoped`. No eval case dispatches a journal through act_gate — no fixture activation needed. |
| `perf_bench.rs` | Legacy-lane read benchmark kept (seeds `projected_ledger_entries` history directly — the read path under test); seeds → `insert_chart_account_scoped`. |
| `finance_harness_race.rs` `real_commit_race_exactly_one_winner` | Single-winner/conflict/version/event-count asserts unchanged; the trailing "bookings landed" assert (retired projector output) replaced by STRONGER append-only asserts: `chart_of_accounts` stays empty (no auto-upsert) + `projected_ledger_entries`/`book_journal_lines` both `=0` after a winning commit. |
| `copilot_evals.rs` `expired_proposal_swept_and_resumed` | Poll hardened, not weakened: it previously broke the instant status left `awaiting_approval` (i.e. on `running`, racy vs the spawned resume) then asserted `Completed`; it now polls to `is_terminal()`. The `Completed` assertion is identical. |
| `finance_commands.rs` `committed_command_writes_receipt_effects_audit_atomically` | `projected_ledger_entries`=2 assert → `=0` + added `book_journal_lines`=0 — the raw `ledger::commit` now appends only the event; projection lives on the journal.post pipeline (covered by `finance_posting`). Atomicity/receipt/effect-identity asserts unchanged. |
| `finance_posting.rs` `legacy_bridge_projection_parity` | Preserved by seeding legacy history directly (events `runtime='legacy'`, 3 `projected_ledger_entries` rows, `current_balance` cache, `tax_postings` row) — byte-shape identical to the retired projector output, so the parity diff still proves canonical output equals what legacy wrote. |
| `finance_posting.rs` | `activated_tenant_posts_and_reads_canonical` uses canonical `post(&fx,input)` (`JournalPosting`, 75.0000) instead of `accounting::post_journal_entry`; `wrong_lane_command_type_rejects_at_commit`→`secondary_marker_commits_on_any_lane` (SECONDARY commits, `dynamic_version=1`, canonical metadata); `canonical_runtime` removed from `unmapped_command_type_rejects_at_commit`. |
| `finance_copilot_act_gate.rs`, `finance_controls.rs`, `finance_simulation.rs`, `cutover_rehearsal.rs`, `finance_migration.rs`, `schema_diff.rs`, `v2_operator_surface.rs`, `api_v2_surface.rs`, `public_journeys.rs`, `finance_*` domain files | UNCHANGED — already canonical (act_gate assertions), reads-only uses of frozen tables, migration-tool seeds, or schema inventory. |
| `account_commit`/`account_upsert_payload` harness fixtures | DELETED with zero callers (`payloads.rs`); `journal_commit`/`journal_entry_payload` kept (still used). |

Lost assertions: none identified — every deleted path's behavioral proof was
either already covered on canonical surfaces or ported above. The two
v1-request-validation pins (`limit/offset < 0 → BAD_USER_INPUT`) are replaced
by `session_bad_uuid` scalar-coercion pinning plus `reads_integration`
malformed-cursor `Validation` coverage.

## Decoders / legacy readers — tool scoping

`finance/migration` is the sole consumer of legacy row readers
(`verify.rs`, `recovery.rs`, `backfill.rs`, `postcheck.rs`, `fence.rs` read
`projected_ledger_entries`/`tax_postings`/legacy `events` rows). No legacy
write path is reachable from runtime modules: `ledger/projections.rs` exports
only the event-type constants (`ACCOUNT_UPSERT` retained — `backfill.rs:171`
matches migrated history by it); `ledger/dispatch.rs` exports `registered`
only; `src/contacts.rs` deleted.

## Commands + counts

```bash
cd apps/core
CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings                 # PASS (clean)
CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings  # PASS (clean)
CARGO_INCREMENTAL=0 cargo test                                                # PASS 200/0 failed/0 ignored
SKIP_DOCKER_TESTS=0 python3 ../../scripts/run-suite-counted.py --min-executed 500 --max-ignored 0 --timeout-seconds 5400 -- cargo test --locked --manifest-path tests-container/Cargo.toml
# → suites=72 executed=662 passed=662 failed=0 ignored=0 rc=0 elapsed=501s
# → FINANCE-GATE-PASS
```

DB engine: PostgreSQL via testcontainers on Docker 29.7.2 (evidence run
`SKIP_DOCKER_TESTS=0`).

## Not deleted, and why

- `chart_of_accounts` / `projected_ledger_entries` / `tax_postings` tables +
  `current_balance` column: kept per RM-04/05/06 (migrator + legacy-lane
  reads). No DDL touched — `migrations/` was out of scope.
- `TransactionStatus`, `SecureUrlResult`, copilot GraphQL surface: live
  schema (other resolvers still return them).
- `ledger/projections.rs` constants: event-type vocabulary for commit
  metadata + migration backfill matching.
- `workspaces::preferences` etc.: non-financial v1-adjacent services — only
  the financial REST routes were in scope; no `/api/v1/preferences` mount
  ever existed in `api/mod.rs` (comment-only reference in CORS docs).
- `posting::bridge::run` public boundary + `resolve_accounts`: kernel
  contract preserved per RM-21.
- `accounting::service` lane-aware readers (`list_accounts`, `ledger_page`,
  `account_ledger_page`, `overview`, `trial_balance`, reports): only the REST
  routes died; services still serve the copilot read tools + legacy-lane
  reads until migration completes.

## Patch files

None needed for the lane's own scope. One **out-of-scope repair** rides in
the PR diff instead of a `patches/` drop (called out per the lane protocol):
`apps/core/src/local/http.rs` — `let Some(local)` → `let Some(_local)` in
`runtime_config`. Integration tip `edfd05c` (HC11-B post-merge) dropped the
`graphqlUrl`/`websocketUrl` fields that consumed `local.port`, leaving the
binding unused and breaking `clippy -D warnings` on the merge result; the
binding stays because the `else` arm is the hosted-mode short-circuit.
Everything else fits the allowed paths (`apps/core/src/**` minus
`migrations/`, `db/`, `finance/commands/`, `finance/migration/`, `local/`;
`apps/core/tests/`; `apps/core/tests-container/tests/`; this doc).
`apps/web`, `apps/mobile`, `packages/` were not touched — v1 REST client
deletion on the JS side belongs to the client lane (HC11-B).
