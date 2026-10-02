# P05 evidence

Branch: `devin/p05-authorization` off `finance-os/integration` @ `1901c51`.
DB engine: PostgreSQL 15 (testcontainers `postgres` image via the P02
harness). All cargo invocations ran with `CARGO_INCREMENTAL=0`,
sequentially on the shared repo-root `target/`.

## Required verification (executed in order)

| # | Command | Result |
|---|---------|--------|
| 1 | `cd apps/core && CARGO_INCREMENTAL=0 cargo test` | **pass** — 35 executed, 0 failed (25 lib unit + 5 finance_properties + 2 golden_parity + 3 workspaces; 0 doc-tests) |
| 2 | `docker info >/dev/null` | **pass** (Docker available; container tests ran, not skipped) |
| 3 | `CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml` | **pass** — 84 executed, 0 failed, 0 skipped across 19 test binaries (incl. `finance_authorization`: 14/14) |
| 4 | `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings` | **pass** — clean (only pre-existing `dsir` future-incompat note) |
| 5 | `CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | **pass** — clean |

Step-1/4 note: `apps/core` compiled with the controller-owned one-liner
`pub mod authorization;` in `finance/mod.rs` applied locally (uncommitted —
the path is controller-owned). Steps 3/5 exercise the module bytes as
committed via `#[path]`-includes, independent of wiring. `rustfmt --check`
is clean on all files this lane added.

## Tests added — `tests-container/tests/finance_authorization.rs` (14)

Executed 14, skipped 0, failed 0 (final run: `ok. 14 passed; 0 failed` in
7.44s).

| test | proves |
|------|--------|
| `resolved_context_binds_catalog_truth` | context fields come from catalog rows (principal/entity/org/role/scopes/route/version/channel) |
| `wrong_entity_references_cannot_rebind` | foreign/fabricated entity ids → `RESOURCE_NOT_FOUND`; no-membership → `FORBIDDEN`; unmapped tenant → `FORBIDDEN`; non-UUID dev identities can't become catalog principals |
| `resolution_never_opens_tenant_connection` | pool DB dropped (terminate + DROP) → resolve/mint/accept still succeed — claim path never touches tenant I/O |
| `execution_binding_verified_inside_tenant_tx` | tenant-side verification: fabricated book → `RESOURCE_NOT_FOUND`; entity-A ctx on tenant-B schema → `entity_binding_mismatch`; DRAFT book → `book_not_active` |
| `scoped_role_mapping_gates_by_membership_scopes` | role→capability matrix gated by `granted_scopes`; deny-by-default on unknown roles |
| `claim_binds_and_consumes_exactly_one_operation` | binding (subject/entity/book/action/digest/version/channel), binding-mismatch deny, bound-command deny, single-use, idempotent re-accept |
| `expired_claims_and_outstanding_bound` | expired claim denies; 32-claim outstanding bound → `RETRYABLE_CONFLICT` |
| `claim_scope_cannot_widen_past_context` | book binding beyond resolved scope → `claim_scope_mismatch`; malformed digest refuses |
| `revocation_linearizes_before_inflight_acceptance` | **linearization**: revoke tx holds membership FOR UPDATE; accept provably queues on the row (pg_stat_activity); revoke commits → accept denied `FORBIDDEN`, claim stays ISSUED, no new mints |
| `rescope_version_bump_invalidates_inflight_claim` | **linearization, rescope flavor**: `authorization_version` bump (membership stays ACTIVE) → in-flight claim denied `authority_version_moved`; fresh mint pins new version and succeeds |
| `committed_acceptance_survives_later_revocation` | **linearization, reverse order**: caller-tx accept holds lock, revoke queues, accept commits → claim ACCEPTED and remains consumable only by its command; later mints denied |
| `local_channel_uses_same_catalog_authority` | `LOCAL_USER_ID` resolves through real membership — no local bypass; LOCAL channel claims work |
| `worker_principal_re_resolves_and_revocation_stops_it` | service-principal worker path; revocation → resolve/deny; recovery fails closed |
| `recovery_rechecks_narrow_claim_never_regrants` | recovery re-resolution returns the narrow claim; post-revocation recovery denied |

## The linearization point (explicit, catalog-side only)

`entity_memberships` row, `SELECT … FOR UPDATE`, inside the claim's catalog
transaction (see `claims.rs` module docs). Every authority-affecting write
(membership END/SUSPEND, `authorization_version` bump) is an UPDATE on that
same row, so it serializes with mint/accept transactions holding the lock.
Whichever commits first defines the order — READ COMMITTED statement
snapshots make the loser observe the post-commit row. No atomicity is
claimed across catalog↔tenant databases (ADR-0002); the tenant command tx
runs strictly after acceptance.

## Design escalations for the controller

1. **`authorization_version` is the revocation revision** — claims pin it;
   a rescope that keeps the membership ACTIVE still invalidates in-flight
   claims (tested). If identity lifecycle ops later gain an "end without
   bumping" path, they would bypass the fence — the bump must stay coupled
   to authority change.
2. **`resolve_recovery` keeps `claim.channel`** for provenance (a REST-minted
   claim recovered by a worker still records REST). No broad recovery
   channel exists.
3. **`bound_command_id` is optional at mint** — a claim may bind the command
   identity early (idempotent-dispatch intent) or on first acceptance.
4. No `sha2`/`serde` dep: `payload_digest` is the caller's 64-hex string
   (canonicalization is P06's command-envelope job). Keep it that way or
   move hashing into the envelope — never duplicate it here.
5. `ResolvedRoute` re-reads the tenant row per resolution (not the 30s
   routing cache) — cached metadata is fine for throughput but authority
   checks must see current catalog truth (§19.1).
