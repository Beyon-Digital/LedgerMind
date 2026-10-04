# HC02 — Operation authorization, period fencing and book isolation

Closes LM-PAR-01/02/03 at the service boundary (`uow::execute`), not just HTTP
middleware. Integrated on `finance-os-hard-cutover/integration`.

## LM-PAR-02 — operation authority at the service boundary

- New `src/finance/commands/authority.rs`: a sorted static registry binding
  **321 finance operations** to their `OperationPolicy` —
  `capabilities` (any-of, mirroring each domain service's own `require`),
  `claim_required` (server-side claim policy the caller cannot disable),
  `approval_bound`, `contract_version`, and declared `effects`. Ops absent
  from the table are rejected `FORBIDDEN:unmapped_operation` — unmapped work
  can no longer be recorded-but-unauthorized. Copilot/agent event types
  (`run.*`, `tool.*`, `message.*`, `proposal.*`) are not command-envelope
  ops and are correctly absent.
- `authority::authorize()` runs inside `uow::execute` immediately after
  `envelope.validate()` (§6.4 step 2b) — before routing, binding verify, or any
  transaction. Denials are audited and never consume a claim.
- `journal.post` is `claim_required: true`, capability-bound
  (`journal:post`) **and `approval_bound`**: a `DATA_ENTRY` principal holding
  ledger scopes is denied `capability:journal:post` before effects; a
  `FINANCE_MANAGER`/owner passes. A claim does not substitute for the
  capability (`mint_claim` is weakly gated — any ACTIVE member may mint, so
  a bare claim proves nothing about posting authority).
- `approval_bound` is the *only* flag that lets an `approval_id`-carrying
  envelope skip the capability/claim gates: for flagged ops the approval
  artifact itself is the grant. `authority::verify_bound_approval` then runs
  inside the tenant transaction (`approvals ... FOR UPDATE`) and checks
  integrity — row exists (`approval_ref_invalid`), `entity_id`/`book_id`
  match the resolved context (`approval_scope_mismatch`), and
  `bound_digest` equals `envelope.bound_artifact_digest()` — the
  `payload_digest` view with `approval_id`/`source_refs` neutralized, the
  same normalization `grounding`'s `intent.bound_digest` computes
  (`approval_digest_mismatch`). Lifecycle verdicts (state, expiry,
  consumed) stay with the handler's `verify_binding` so denials still
  produce durable `DENIED` receipts. This proves the HC02 clause "an
  authorized invoice can post its constrained journal without gaining
  manual-post permission": `finance_agent_grounding`'s approval flow
  executes `journal.post` with no `journal:post` capability. Only
  `journal.post` is flagged `approval_bound`; every other approval-carrying
  op keeps its capability gates (`approval_id` = provenance, not grant).
- Claim verification extended in `accept_claim_on_catalog`: the executor
  `Principal` (id + kind) must equal the claim's minted principal — a stolen
  claim presented by another principal rolls back the catalog transaction
  (claim stays `ISSUED`, denial is `FORBIDDEN:claim_principal_mismatch`).
  Existing binding checks stand: action + `payload_digest` equality, `Issued`
  state, expiry, `bound_command_id`, and `lock_membership` (ACTIVE +
  `authorization_version` match — the revocation-versus-execution
  linearization rule).
- Revocation linearization, omitted/stolen/expired/mismatched claims, and
  reader-without-post-capability denial are proven in
  `tests-container/tests/{finance_commands,finance_authorization,finance_posting}.rs`
  (e.g. `claim_digest_mismatch_denies_and_audits`,
  `cross_actor_replay_is_forbidden_without_leak`, and the P05 suite).

## LM-PAR-03 — PRIMARY/SECONDARY separation

- `posting::bridge::run` rejects any book whose `kind != PRIMARY`
  (`FORBIDDEN:book_kind_mismatch:secondary_not_postable`) — a generic PRIMARY
  helper can never write a secondary book's balances.
- `books::legs::run_secondary_leg` rejects `kind != SECONDARY`
  (`book_kind_mismatch:primary_not_secondary`) — the secondary path never
  touches primary balances; the constrained journal a SECONDARY leg emits
  posts through the canonical bridge on the secondary book only.
- `JournalPosting::claim_binding(ctx, book_id)` reproduces the exact
  `CommandEnvelope::payload_digest()` the `post_journal` entrypoint builds
  (PayloadView fields: command_type, contract_version, entity_id, book_id,
  target, source_refs, approval_id, policy_revision, payload — byte-identical),
  so test/real callers mint claims against the same digest the kernel derives.
- Post-versus-close and concurrent-allocation behavior proven without sleeps:
  `posting_scope_takes_period_guards_in_lock_order`, the `k-race-a`/`k-race-b`
  FOR UPDATE ↔ FOR SHARE waiter proofs, `concurrent_same_key_submissions_
  linearize`, `loser_reclaims_after_winner_rollback`.

## LM-PAR-01 — fail closed on legacy writes post-activation

- `ledger::command::CommitCommand` gained `canonical_runtime: bool`. Step 0 of
  `commit()` — before validation, dedupe, append, or any projection — rejects
  `canonical_runtime: false` commits on tenants whose
  `legal_entity_profile.migration_state = 'ACTIVE'`:
  `legacy_write_fenced:tenant activated canonical books — this writer is
  retired`. `create_entity_profile` defaults the state to `ACTIVE`, so any
  tenant with a real entity profile is fenced (the "no known bypass stays
  live" clause); the only unmigrated writers are test fixtures seeded without
  a profile row.
- Canonical callers marked `canonical_runtime: true`: `posting::bridge::run`,
  `books::legs` (primary + secondary legs). Legacy callers marked `false`
  explicitly: `graphql::commit_command` (×2), `accounting::service::commit`,
  `copilot::command_gate::forward`, and all test fixtures — the flag is a
  deliberate label, not an inference.

## Test-surface changes

- `finance_harness/payloads.rs` + `commands_integration.rs`: fixture
  `CommitCommand`s carry `canonical_runtime: false` (pre-activation tenants).
- All `journal.post` uow/service callsites mint P05 claims bound to the exact
  envelope digest + derived `command_id` (`claimed_journal_envelope`,
  `claimed_posting_input`, inline mints in race lanes and the silo test).
- `cross_actor_replay_is_forbidden_without_leak` grants the stranger
  `FINANCE_MANAGER` so the receipt check — not the new capability fence —
  remains the tested denial.
- `finance_receivables` gained `provision_book(fx, book, kind)` (book row +
  `FY26-<kind>` fiscal year + June period + 6 role mappings) and
  `secondary_book_issue_rejected` — a SECONDARY book invoice issue is
  refused `FORBIDDEN` with zero `book_journal_lines` written.
  `cross_book_settlement_rejected` now stages the foreign side as a seeded
  `ar_settlement_sources` RECEIPT row bound to a SECONDARY book (a real
  issued credit note can no longer be produced through the runtime: only
  one ACTIVE PRIMARY per entity, and secondary books reject posting) —
  the apply-time `book_mismatch` guard is the behavior under test.
- `rows::insert_settlement` switched to `ON CONFLICT DO NOTHING` (all
  unique indexes): `settlement_id` is a deterministic identity of
  (entity, kind, source_ref), so racing creators collide on the pkey as
  well as the natural key — the narrower column inference let the pkey
  error escape `concurrent_allocations_linearize_without_drift`.
- `silo_tenant_executes_identically` pins `migration_state: 'MAPPED'`
  (pre-activation) since `create_entity_profile` now defaults `ACTIVE` —
  keeping the DSN-route proof on the pre-activation kernel path by design.
- `finance_jobs` uow probe moved `test.stage` → `workflow.preview.create`
  (mapped, capability-free) since unmapped ops now reject at the boundary.
- `#[path]`-include shims: `authority.rs` included as sibling module in
  `finance_commands.rs` + `finance_posting.rs` so `super::authority` resolves
  identically to the post-wiring build (byte-identical files under test).

## Commands

- `cargo clippy --all-targets -- -D warnings` (lib): clean.
- `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings`: clean.
- `cargo fmt --all` / `cargo fmt --manifest-path tests-container/Cargo.toml --all`: applied.
- Affected suites (real PG via testcontainers, Docker 29.7.2):
  `finance_commands` 24/24, `finance_authorization` 14/14,
  `finance_posting` 17/17, `finance_evidence` 10/10, `finance_jobs` 12/12,
  `finance_close` 13/13, `finance_consolidation` 8/8,
  `finance_operations` 20/20, `finance_temporal` 29/29,
  `finance_simulation` 5/5, `commands_integration` 1/1,
  `finance_agent_enterprise` 11/11, `finance_agent_grounding` 14/14,
  `finance_receivables` 19/19 — 197 executed, 0 failed, 0 ignored.
- Full counted suite: `scripts/run-suite-counted.py --min-executed 500
  --max-ignored 0 -- cargo test --locked --manifest-path tests-container/Cargo.toml`
  → see `hc02-container-suite.log`.

## Migration effects

None — no schema changes. `authority.rs`'s POLICIES table is compiled code;
claims reuse the existing `authorization_claims` catalog table.

## Known deferrals (within HC02 scope per plan)

- `claim_required` is set for `journal.post` only; other critical ops keep
  their existing approval-binding path (server policy expansion lands with
  the caller migrations in HC04+).
- `effects` declarations are filled where observed; remaining domains declare
  theirs during the HC03 projection cut, which owns the effect vocabulary.
- REST/GraphQL/legacy writers are *marked* (`canonical_runtime: false`) and
  fenced on activated tenants; their migration to typed commands is HC04/HC07.
