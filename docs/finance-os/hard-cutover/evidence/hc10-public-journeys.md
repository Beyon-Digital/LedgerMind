# HC10-A — public money journeys E2E (HC-T07, HC-T08)

Lane evidence. Both journeys run **only** through the public v2 HTTP
surface (`core_lib::api::v2::v2_router()` mounted in-process on
`axum::Router::oneshot`, two minted principals — owner + approver — for
separation-of-duty). No domain service is invoked by the tests; the one
exception is deriving a proposed match's `match_id` via the pure
`reconciliation::service::digest::match_identity(session_id,
candidate_id)` naming convention, which is the documented public identity
scheme the wire result hands to clients (see Gap table G2).

Branch: `finance-os-hard-cutover/hc10a-public-journeys` (base
`finance-os-hard-cutover/integration` @ `a433534`).

Files:

- `apps/core/tests-container/tests/public_journeys.rs` — the two tests.
- `apps/core/tests-container/tests/common/v2_client.rs` — NEW shared
  helper (`V2Client`: `cmd`/`read`/`outcome`/`must` over the v2
  envelope). Registered via `pub mod v2_client;` in `common/mod.rs`
  (the only edit to an existing common file — flagged per lane rules).

## Commands executed

```bash
cd apps/core
CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings
# Finished dev profile — 0 warnings, 0 errors

SKIP_DOCKER_TESTS=0 CARGO_INCREMENTAL=0 cargo test --locked --manifest-path tests-container/Cargo.toml --test public_journeys
# running 2 tests
# test hc_t08_money_out_public_journey ... ok
# test hc_t07_money_in_public_journey ... ok
# test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured
```

Environment: testcontainers on `postgres:11-alpine` (Docker 29.7.2) —
all assertions below ran against a real Postgres, never skipped.

## HC-T07 — money-in public journey: PASS

| # | Step (spec) | Public surface used | Asserted |
|---|-------------|--------------------|----------|
| 1 | create + issue invoice, read frozen snapshot | `commercial.document_series.upsert`, `commercial.party.create`, `commercial.document.draft`, `commercial.document.issue`; reads `commercial/get_header`, `evidence/get_object` | issued header `snapshot_digest` (64-hex) == evidence `checksum_sha256`; stable receipt SUCCEEDED |
| 2 | materialize AR open item | `receivables.open_item.materialize`; read `receivables/get_open_item` | `open_amount` "300.0000", lifecycle `OPEN` |
| 3 | record partial receipt, allocate | `payments.receipt.record` (120, `targets: []`), `payments.unapplied.apply` (120) | settlement residual "120.0000"→"0.0000"; item `allocated_total` "120.0000", `open_amount` "180.0000" |
| 4 | excess unapplied cash | receipt 200 → apply 180 → `payments.refund.record` (20) | settlement residual "20.0000"→"0.0000"; item SETTLED "0.0000" |
| 5 | import bank statement | `banking.import.stage`/`parse`/`commit` (4-line CSV ≤100 B wire cap); read `banking/get_import` | committed import id |
| 6 | match / reconcile | `recon.session.open` (1000→1290), `recon.candidates.generate`, `recon.match.confirm`+`commit` per proposal, `recon.adjustment.record` (FEE on the −10 line), `recon.line.ignore` fallback, `recon.session.close` | committed matches link `payment_a` + `payment_b` (refund linked when proposed); every line leaves PENDING; session close SUCCEEDED |
| 7 | aging / statements / GL tie-out | reads `reporting/ar_aging`, `reporting/customer_statement`, `reporting/control_tie_out`, `reporting/money_snapshot` | ≥4 statement lines; every tie-out row `difference` == "0.0000" |
| 8 | reverse / correct | `payments.allocation.reverse` (alloc B → item open "180.0000"), `payments.unapplied.apply` (re-apply 180 → SETTLED), `corrections.payment.correct` (receipt A → new source_ref, same 120) | exact residual/open round-trips; correction SUCCEEDED; post-correct tie-out all "0.0000" |
| 9 | retry same source/key | replay `payments.receipt.record` key `t07-rcpt-b` | `replayed: true`, identical `command_id`, no second settlement; `/outcomes/{op}/{key}` + `/outcomes/by-id/{command_id}` recover the receipt; mutated payload under same key → `409 IDEMPOTENCY_CONFLICT` |

## HC-T08 — money-out public journey: PASS

| # | Step (spec) | Public surface used | Asserted |
|---|-------------|--------------------|----------|
| 1 | create bill (draft + register) | `commercial.document.draft` (BILL), `payables.bill.register` ×3 (`allow_ref_collision: false`) | bill ids |
| 2 | preview / approve | `payables.bill.submit` binds post-intent approval; read `payables/get_approval` REQUESTED; `payables.bill.decide` | owner (requester) decide → `FORBIDDEN` self-approval (SoD); approver decide → post + materialize open items |
| 3 | disabled live provider never reports money sent | `payments.prepare` (`connector: "LIVE"`) on bill C → `payments.release`; read `integrations/list_attempts` | `RELEASE_DISABLED` parked + `payment_id: null`; zero provider attempts recorded |
| 4 | stale approval invalidation | prepare SANDBOX intent on bill A → `payments.approve` → `commercial.beneficiary.revise` (expected_revision bound) | `approvals_invalidated: 1` + `reapproval_work_items` non-empty; release → `4xx` with `stale` reason |
| 5 | allowed sandbox payment — record ≠ release | re-prepare → approve → `payments.release` (SANDBOX) | `RELEASED_SANDBOX` + internal `payment_id`; bill A item SETTLED "240.0000" |
| 6 | record external payment + allocate + race | `payments.payment.record` (40, `provider_source` ach-net/evt-9001) → 2× concurrent `payments.unapplied.apply` (tokio::join) | exactly one apply SUCCEEDED; `allocated_total` "40.0000", `open_amount` "20.0000" — single valid outcome, no double-spend |
| 7 | duplicate external transfer | same `provider_source` under fresh key; then mutated amount | `deduplicated: true` + same `payment_id`; mutated → `409 IDEMPOTENCY_CONFLICT` |
| 8 | reverse / re-apply + reconcile bank line | `payments.allocation.reverse` (winner) → `payments.unapplied.apply`; 1-line import −240 → `recon.session.open`/`candidates.generate`/`match.confirm`/`match.commit`/`session.close` | committed match `linked_payment_id` == the sandbox-released payment |
| 9 | AP / GL tie-out | reads `reporting/ap_aging`, `reporting/vendor_statement`, `reporting/control_tie_out` | `totals[0].total` "100.0000" over 2 items (bill C 80 + bill B residual 20); every tie-out row `difference` "0.0000" |
| 10 | retry same source/key | replay `payments.payment.record` key `t08-pay-p1` + outcome reads | `replayed: true`, identical `command_id`, no duplicate posting |

## Unreachable-domain gaps / surface findings

No journey step was BLOCKED — every spec step has a real public path.
Three findings for the controller (none fabricated around):

| # | Finding | Evidence |
|---|---------|----------|
| G1 | **`banking.import.stage` `content` is capped at 100 bytes on the wire.** `content` decodes via `list_field` (`MAX_BATCH_ITEMS = 100`), so a staged statement must fit in 100 bytes of UTF-8 — real statements need chunked/multi imports (the test ships a 64-byte 4-line CSV and a 20-byte 1-line CSV). If bigger staging is intended, it needs a dedicated content path (e.g. evidence-object reference), not the generic list decoder. | `INVALID_REQUEST batch_too_large:max:100` on `content` |
| G2 | **No public read lists a session's proposed matches.** `recon.candidates.generate` returns `candidate_id`s; the match id is `digest::match_identity(session_id, candidate_id)` — clients must recompute the deterministic digest (the test calls the `pub` pure function; the TS client would reimplement it). A `reconciliation.session_matches` read would close this client-contract gap. | reads registered: `fetch_session{,_line,_lines}`, `fetch_bank_line`, `fetch_match`, `match_left_lines`, `fetch_adjustment{,_by_key}`, `match_events` |
| G3 | **Lane-level `receivables.allocation.apply` / `payables.allocation.apply` on payment-sourced settlements does not post the advance↔control reclass journal** — only `payments.unapplied.apply` / `payments.allocation.reverse` do (AR: DR advance / CR control; AP: DR control / CR advance). Applying a parked receipt/payment through the lane op settles the subledger while leaving GL on the advance account — `control_tie_out` then reports a real divergence (observed: AR GL "300.0000" vs expected "0.0000"). Either the lane ops need the same reclass, or they should reject `receipt`/`payment` sources. | both journeys drive allocation/reverse exclusively through `payments.unapplied.apply` + `payments.allocation.reverse`; the earlier lane-op draft failed tie-out exactly as described |

## Patch files

None — no shared-surface edits were needed. (`common/mod.rs` gained only
`pub mod v2_client;` to register the new helper module, inside the
allowed common/ surface.)

## Blockers

None.
