# HC10 Independent Review — integrated cutover rehearsal gate

- **Reviewer:** independent Devin session `devin-af33e6f0d9734bfeb7a3da42abbb59fb` (did not implement HC10)
- **Reviewed SHA:** `230010b0154557f050c90436c48b911840a2b93f` on `finance-os-hard-cutover/integration` (`git rev-parse HEAD` confirmed; tip did not move)
- **Date:** 2026-10-05
- **Method:** adversarial re-verification — spec + evidence docs read first, claims re-derived from the code, blocking suite re-run end-to-end on the reviewer's own VM.

## Reviewer's own suite re-run (Check 1)

```
cd apps/core && SKIP_DOCKER_TESTS=0 python3 ../../scripts/run-suite-counted.py \
  --min-executed 500 --max-ignored 0 --timeout-seconds 5400 \
  -- cargo test --locked --manifest-path tests-container/Cargo.toml
```

Observed (log: `/tmp/hc10-review-suite.log` on the review box; summary line):

```
run-suite-counted: suites=73 executed=663 (passed=663 failed=0) ignored=0 rc=0 elapsed=846s
FINANCE-GATE-PASS
```

- 73 suites = 71 test binaries + `unittests src/lib.rs` + `Doc-tests core_container_tests`.
- Reconciled with the committed evidence log `hc10ab-container-suite.log` (72/658/0/0): that run predates hc10d — it has 70 binaries, no `v2_operator_surface` binary, `api_v2_surface` carried 2 tests. Tip adds `v2_operator_surface` (+1 binary, +3 tests), hc10e `v2_allocation_reclass_tie_out` (+1 test), hc10g `hc10g_import_evidence_ref_and_session_matches_read` (+1 test) → expected 73/663; observed exactly that.
- Docker-backed: testcontainers `postgres:11-alpine` engine present; `finance_harness/docker.rs::gate_decision` fails closed (panics) when the engine is absent and `SKIP_DOCKER_TESTS` is unset — the green run cannot be a silent skip. `SKIP_DOCKER_TESTS=0` is do-not-skip (verified in the gate truth table).

**Verdict: PASS.**

## Check 2 — Journeys drive the mounted router / public API only

- `public_journeys.rs` (3 tests: `hc_t07_*`, `hc_t08_*`, `hc10g_import_evidence_ref_and_session_matches_read`): every journey step goes through `common/v2_client.rs`, which issues real `router.clone().oneshot(req)` HTTP requests against `app_router_inner`-mounted routers (`v2_router` + `api_router`) with full auth/entity/book headers. Fixture (lines ~93–298) seeds via `execute_unprepared` / `context::provision_primary_book` / `identity::map_existing_tenant` — permitted by ACCEPTANCE.md ("isolated fixtures may seed prerequisite data"). Grep finds no `service::`, `execute_unprepared`, or `digest::` calls in test bodies after the fixture. The earlier `match_identity` client-digest exception noted in hc10a evidence is gone — hc10g replaced it with the mounted `reads/reconciliation/session_matches` route.
- `v2_operator_surface.rs` (3 tests): `operator_cutover_chain_through_public_routes` drives open → backup → rehearse → preflight → quiesce → expand → external_scan → verify → approve → activate → postcheck → status → list_operations **all** through `cmd()`/`get()` oneshot router calls, asserting the mounted routes' request/response contracts (incl. `pending_approval` handshake, receipt fields, and `/capabilities` `available: true` for the new mounts). Two documented service-level escapes: `drain_backfill` calls `migration::service::run_backfill_once` — `migration.backfill.batch` is `internal` by design (no public route), and the helper invoked is literally the same function the worker lane calls (`finance/jobs/compose.rs:256`); the approval is minted via `workflow::service::request_approval`/`decide_approval` as fixture prerequisite, while `migration.approve` itself is wire-driven and bound to that approval id. Both escapes are commented in-code and do not perform the operator action under test.
- `cutover_rehearsal.rs` (8 tests): **deviation.** `open_to_expanded`, the verify/approve/activate/resume helpers, and `mint_approval` call `migration::service::*` / `workflow::service::*` **directly** (not via the router). The file documents this itself: "every call is the public `service::*` surface the mounted `/api/v2/finance/commands/migration.*` routes invoke" — and at the lane's base (a433534) the migration ops were library-only, i.e. this suite predates the HC10-D mounts. Cells that have no HTTP surface legitimately require non-wire calls (kill injection via `mark_failed`, `queue::claim` lease-denial probe, `pg_terminate_backend`, DB-level fence triggers, spawned `jobs::standard_host` worker host — `host.run_pass()` is the real worker machinery, and `run_backfill_once` is the real driver). The identical operator chain through the **mounted router** is proven by `v2_operator_surface.rs::operator_cutover_chain_through_public_routes`.

**Verdict: PASS, with noted deviation** — `cutover_rehearsal.rs` is a machinery/rehearsal suite driving the public *service* surface rather than the wire. Wire-level coverage of the same chain exists in `v2_operator_surface.rs`; this is not a library call dressed as a journey — the file states plainly what it drives and why. Reviewer recommendation: a follow-up could re-point `open_to_expanded` at `cmd()` now that the mounts exist, but the gate's intent (each rehearsal step exercised on real machinery) is met.

## Check 3 — Coverage claim (spot-check ~5 routes)

`hc10-domain-coverage.md` claims all 34 domains have a public path or explicit unsupported status. Spot checks (route literal + `wire::command`/`wire::read` registration + merge into `domains::router()` → `v2_router()` → `app_router_inner` merge at `lib.rs:402`):

| Claimed op/read | Mount | Reachable |
|---|---|---|
| `receivables.allocation.apply` | `domains/receivables.rs` route + `wire::command` dispatch | yes |
| `payments.unapplied.apply` | `domains/payments.rs` | yes |
| `reporting/control_tie_out` read | `domains/reporting.rs` | yes |
| `treasury.forecast.run` | `domains/treasury.rs` | yes |
| `close.run.open` | `domains/close.rs` | yes |

Generated catalog at tip (parsed from `api/v2/ops.rs`): `OPS` = 304 routed names, `INTERNAL` = 24, `INVENTORY` = 331 rows, `READS` = 246. The docs' summary arithmetic is stale — coverage doc quotes baseline "OPS = 319 (295 routed + 24 internal)" which reconciles exactly (295 + 9 newly routed at hc10d = 304 routed; `INTERNAL` array is a separate static of 24 names), while `hc10-gap-closure.md` claims "OPS count: 320 … INVENTORY: 326 rows. READS: 245" — actual is 304/331/245 at hc10d's own tip (246 at review tip after hc10g's `session_matches` read). **Every claimed op/route physically exists and is dispatched** — the discrepancy is confined to the doc's hand-computed counts.

**Verdict: PASS** (counts-drift recorded as discrepancy D4).

## Check 4 — No test-only accepted feature

All 9 hc10d migration mounts verified in `api/v2/domains/migration.rs` (route strings at ~lines 282–338 + `wire::command` dispatch to `service::*`, plus `reads/migration/list_operations`): `migration.backup`, `.preflight`, `.quiesce`, `.rehearse_restore`, `.external_scan`, `.verify`, `.approve`, `.postcheck`, `.status` — joining the pre-existing `open`, `expand`, `activate`, `rollback`, `resume` (15 `migration.*` names in the ops catalog). `core.accounts.upsert` mounted in `domains/accounts.rs` (handler ~line 23 via `wire::command`, route at ~line 50) and the domain router is merged (`domains/mod.rs:44`). All present in `OPS`/`INVENTORY`/`READS`; `migration.backfill.batch` correctly remains internal-only. Capabilities endpoint proves `available: true` at runtime (asserted in `v2_operator_surface.rs`).

**Verdict: PASS.**

## Check 5 — Worker deployment

- `apps/core/Dockerfile`: `cargo build --release --bin core --bin core-worker` (line ~15); runtime stage copies **both** `core` and `core-worker` to `/usr/local/bin/` (line ~24).
- `docker-compose.yml`: `worker` service (line ~75) with `entrypoint: ["/usr/local/bin/core-worker"]`, `depends_on: core`, and `FINANCE_WORKER_*` env wiring.
- `.github/workflows/rust-release.yml` (line ~114): builds `--bin core --bin core-worker`, sha256s and publishes **both** under `apps/core/bin/linux-amd64/`. Landed in-tree via commit `a49bd42` — the hc10d evidence described this piece as an uncommitted patch-file; the actual integration branch contains the committed workflow, so the doc is stale in the *favorable* direction.

**Verdict: PASS.**

## Check 6 — Rehearsal matrix honesty

- `grep -rn "#\[ignore" apps/core/tests-container/tests/` → **0** across the entire suite; 8/8 tests in `cutover_rehearsal.rs` execute (pooled/silo/local cells, kill/restart, lease-denial, zero-drain, worker-host, evidence-anchor, e2e chain). No early-return pass cells; the docker gate is fail-closed (see Check 1), and its opt-out prints a BLOCKED marker the harness reports.
- Local-plane evidence is honest: the HC-T18 local cell was recorded BLOCKED (harness limitation) in the rehearsal doc, then genuinely closed by hc10f/hc10h real-process rehearsal — `scripts/local-plane-rehearsal.sh` and `evidence/hc10-local-plane.log` (11.6 KB of real postmaster/worker boot output) exist and show the two documented quirks (F-1 stale-owner claim, F-2 orphaned postmaster reaping) rather than claiming a clean pass. The operator-scope limitation of local `migration.*` is documented, not glossed.
- Honesty caveat for the record: `run-suite-counted.py` counts early-return passes as executed — mitigated by the fail-closed gate and by reviewer's grep for `-> Option`/`else { return }` shapes in journey files (none in the pass-path of these tests).

**Verdict: PASS.**

## Check 7 — Reclass fix (`v2_allocation_reclass_tie_out`)

Present at `api_v2_surface.rs:1055`; observed `ok` live in the reviewer's run. Asserts:

- AR apply posts `journal_id`/`payment_id` and control tie-out `gl_balance == expected`, `difference == "0.0000"`, `clean == true`;
- reverse restores `300.0000/300.0000/0.0000` and reopens the receivable item to `OPEN`;
- AP leg symmetric (`200.0000`), plus a non-payment-source credit-note negative case (`journal_id` null — reclass correctly payment-gated).

Machinery verified in source, not just the test: `settlements/payments.rs::{reclass_journal, reclass_apply_for_settlement, reclass_reverse_for_settlement}` (AR posts DR CustomerAdvance / CR ArControl with deterministic `pay:{id}#apply:{cmd}` dedupe; AP mirror via `AccountRole::ApControl`/`VendorAdvance`), composed into `receivables/service.rs` (apply ~259, reverse ~360), `payables/service.rs` (~681/779), and `receivables/issue_hook.rs:145` (void-invoice reverse reclass, commit `0bfbf98`).

**Verdict: PASS.**

## Discrepancies found

- **D1 — missing evidence file:** `hc10-final-container-suite.log` (named in the review brief) does not exist in the evidence directory. The set carries `hc10ab-container-suite.log` instead — internally consistent (72/658/0/0) but a **pre-hc10d** run: no `v2_operator_surface` binary, `api_v2_surface` had only 2 tests. Final post-integration counts come solely from this review's own re-run (73/663/0/0). The gate still holds, but the committed final-suite log is absent and should be dropped from the next counted run if traceability of the in-repo artifact is required.
- **D2 — service-level rehearsal chain:** `cutover_rehearsal.rs` chain-progression helpers drive `migration::service::*`/`workflow::service::*` directly, not the mounted router (documented in-file; suite predates the mounts; wire-proven chain exists in `v2_operator_surface.rs`). Deviation from a strict reading of "public API only", not fabrication.
- **D3 — doc wording overstatement:** `hc10-cutover-rehearsal.md` describes `spawned_host_processes_public_migration_chain` as draining "the chain staged by the public `migration.expand` command" — the test stages via `migration::service::expand_operation` (the function the command invokes), not the route. In-code comment is accurate; the doc sentence overstates.
- **D4 — stale catalog counts:** `hc10-gap-closure.md` claims OPS=320 / INVENTORY=326 / READS=245; generated `ops.rs` at hc10d's own tip has 304 routed + 24 internal op names, 331 inventory rows, 245 reads (246 at review tip). All claimed ops/routes verified present; only the summary arithmetic is off.
- **D5 — ledger not updated:** `tasks.json` still shows `HC10.state = "planned"` / `evidence: null` — controller-owned; flag for the controller to mark merged_verified, not a review defect.
- **D6 — fixture escapes in `v2_operator_surface.rs`:** approval mint via `workflow::service::*` and `drain_backfill` via `run_backfill_once` directly — both documented; the latter is byte-identical to the worker lane's driver (`finance/jobs/compose.rs:256`).

## Final verdict

**PASS** — the integrated tip `230010b0` satisfies the HC10 gate on independent re-verification: blocking suite re-runs green at the exact expected scale (73 suites / 663 executed / 0 failed / 0 ignored), journeys and operator surfaces are genuinely wire-driven (with one transparently documented service-level rehearsal suite whose chain is wire-proven elsewhere), all newly mounted ops exist and dispatch, worker packaging is real and shipped, the rehearsal matrix is honest (zero ignored tests, fail-closed docker gate, truthful local-plane limitations), and the reclass tie-out asserts the required 0.0000 control equality. All discrepancies found are doc-hygiene deviations (D1–D6), none of which change the gate's truth.

HC10 may be marked `merged_verified`; recommend addressing D1 (commit the final suite log or point tasks.json at the review run) and optionally re-pointing `cutover_rehearsal.rs` helpers at the mounted routes as a hygiene follow-up before HC11 deletion proceeds.
