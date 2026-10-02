# P06 evidence — command UoW, idempotency receipts, audit, effect identities

Worker lane `kernel` / resource `command-kernel` / branch
`devin/p06-command-kernel` off `finance-os/integration`.

## Gates run (from `apps/core`, `CARGO_INCREMENTAL=0`, one cargo process at a time)

| Command | Result |
|---|---|
| `cargo test` (default suite) | **152 passed / 0 failed / 0 ignored** |
| `cargo test --manifest-path tests-container/Cargo.toml` | **106 passed / 0 failed / 0 ignored** — every suite incl. `schema_diff`, `reads`, `perf_bench`, `db_routing` |
| `cargo clippy --all-targets -- -D warnings` | clean (0 warnings in-workspace) |
| `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | clean (0 warnings in-workspace) |

`tests-container` breakdown: `finance_commands` 21, `finance_authorization`
14, `copilot_runs` 27, `finance_context` 7, `finance_identity_provisioning`
7, `finance_identity` 5, harness `faults`/`fixtures`/`race` 3+3+3,
`replay`/`gate` 2+2, plus `commands_integration`, `contacts`,
`copilot_evals`, `copilot_integration` ×3, `db_routing`, `perf_bench`,
`reads` ×2, `schema_diff`, `vault_integration`. No suite skipped (Docker
present; `docker info` OK).

## What the suite proves (all on real Postgres via the P02 harness)

`tests-container/tests/finance_commands.rs` — 16 `#[tokio::test]` integration
cases + digest unit tests `#[path]`-included from the module. Handler-side
effects are committed through `ledger::command::commit` inside the same
transaction, so "no partial state" is a DB-truth assertion, not a mock.

- **Envelope → digest → identity**: canonical JSON normalization (sorted
  keys, recursive null-member drop, array positions preserved) →
  `payload_digest` → deterministic `command_id`; same payload+scope+key ⇒
  same identity across instances/"restarts".
- **Receipts**: `INSERT ... ON CONFLICT DO NOTHING` claim race → loser
  `FOR UPDATE`-reads the winner's row; replay of `(operation, key)` with the
  same digest returns the recorded outcome byte-for-byte and the handler
  call counter proves no re-execution; different digest ⇒
  `IDEMPOTENCY_CONFLICT`.
- **Concurrent same-key**: harness barrier releases N submitters together —
  exactly one `Claimed`, every loser linearizes onto the same receipt;
  verified by single handler-call count and identical receipt rows.
- **UoW atomicity**: handler fails *after* `ledger::command::commit` writes
  events+projections → whole tx rolls back (receipt/events/projections all
  absent); receipt left `RECEIVED` is re-claimed by the next submitter
  (bounded re-claim loop) instead of wedging the key.
- **Denied class**: `FORBIDDEN`/validation failures before the claim and
  denial-class failures in-tx both persist an independent
  `command_audit_events` row (follow-up tx for the post-tx path, so an
  audit failure never masks the denial); denial receipts are terminal and
  replayed, never re-executed.
- **Audit completeness**: every accepted/rejected command emits an event
  carrying principal, membership, tenant/book scope, claim binding
  (`bound_command_id` → `accepted_command_id`), phase, outcome, before/after
  digests, correlation/causation.
- **Effect identities**: `effect_identity(command_id, "ledger-event:0")`
  deterministic across replay — derivable without re-reading rows; the
  replay's `business_ids`/`effects` are byte-identical to the original run.
- **Claims (P05)**: one accepted command consumes its claim
  (`accepted_command_id` set inside the UoW via `accept_claim_in_tx` on the
  catalog conn); a second command on the same claim ⇒ `CLAIM_CONSUMED`;
  claim↔command digest mismatch ⇒ `CLAIM_DIGEST_MISMATCH`.
- **Period guards**: envelopes declaring posting scope take
  `period_guard_for` `FOR SHARE` in sorted lock order (deadlock-freedom
  under concurrency).
- **Silo parity**: a silo-mode tenant (direct DSN, no pool row) executes the
  identical path — verified end-to-end after seeding
  `legal_entity_directory.status='ACTIVE'` + `legal_entity_profile` +
  `identity`/`commands` DDL on the silo schema.
- **Recovery**: `get_receipt(command_id)` resolves by stable identity for
  the uncertain-commit path (§6.4 step 12).

## Deviations / interpretation calls

See `contract-impact.md` — the three named contract files
(`idempotency-receipt.md`, `audit-event.md`, `effect-identity.md`) do not
exist on the branch; semantics were taken from `command-envelope.md`,
`authorization-claims.md`, `error-vocabulary.md`, and handoff §6/§19, with
each interpretation logged there.

## Notable implementation facts (for the controller)

- Postgres enum-typed columns (`command_state`, `command_outcome`) and JSONB
  columns reject text-format binds — every write uses explicit
  `::command_state`/`::command_outcome`/`::jsonb` casts; reads decode via
  `::text`.
- `uow::execute` handler signature is
  `for<'c> FnOnce(&'c DatabaseTransaction, Invocation) -> Pin<Box<dyn Future + Send + 'c>> + Send + 'static`
  — closures must be passed inline or produced by a typed builder
  (`Box<dyn for<'c> FnOnce(...) + Send>`); a `let`-bound closure cannot
  satisfy the `for<'c>` bound. `Invocation` is owned/Clone so claim-binding
  data survives the boundary.
- The catalog-side claim consume inside the UoW runs on
  `registry.catalog.clone()` (owned `DatabaseConnection`) —
  `&DbRegistry` cannot cross the 'static future boundary.
- `sha256_hex` is dependency-free (hand-rolled); verified byte-exact
  against known vectors. Canonical-JSON semantics are pinned by tests:
  object members with `null` values are dropped recursively (including
  objects inside arrays); array element positions are preserved.
- Module is intentionally NOT wired (`pub mod commands;` pending in
  `finance/mod.rs`); the container test `#[path]`-includes leaf files with
  crate-path shims so the tested bytes are identical to post-wiring.

## Migration requested

One tenant_template migration:
`m2026MMDD_0000ALLOCATE_create_command_tables.{rs,sql}` — allocates id
**tenant_template `000116`** at integration. The `.sql` is byte-identical to
`apps/core/src/finance/commands/migrations/tenant.sql` (`include_str!`'d by
`commands::ddl::TENANT_DDL`); DDL is fully idempotent (`CREATE TYPE` wrapped
in `DO $$ ... EXCEPTION WHEN duplicate_object`, `IF NOT EXISTS` elsewhere).
No global_catalog migration needed.
