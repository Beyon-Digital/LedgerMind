# HC10-C — Accepted-domain coverage map (post-integration)

Branch `finance-os-hard-cutover/hc10c-domain-coverage`, base `finance-os-hard-cutover/integration` @ `a433534`.

HC-T26 re-map: every `canonical_domains` entry in `docs/finance-os/hard-cutover/inventory.json` was captured at baseline (HC00) with `mount: CANONICAL_UNMOUNTED` for nearly every domain. This document is the post-integration truth: for each accepted domain, its NOW-mounted public path — or an honest UNREACHABLE / TEST-ONLY / UNSUPPORTED status — verified by reading the actual router registrations and operation tables, not docs.

## Method

Read from code:

- **HTTP mount**: `apps/core/src/lib.rs:355–414` (`app_router_inner`) mounts `api::v2::v2_router()` at line 402 alongside `/api/v1/*`, `/graphql`, `/ws/chat`, `/health`. `api/v2/mod.rs::v2_router()` = `domains::router()` + `meta::router()` + `readmodels::router()`.
- **Operation catalog**: `api/v2/ops.rs` (generated, "AUTO-GENERATED — HC04 typed v2 surface"): `OPS` = 319 operation names (295 routed + 24 unrouted internal), `INVENTORY` = 316 rows `(op, domain, state, route, unavailable_reason)`, `READS` = 244 read routes across 30 domains.
- **Route tables**: each `api/v2/domains/<domain>.rs` carries its concrete `"/api/v2/finance/commands/<op>"` / `"/api/v2/finance/reads/<domain>/<name>"` route literals; `meta.rs` and `readmodels.rs` carry theirs.
- **Authorization**: `finance/commands/authority.rs` `POLICIES` — 329 entries covering every catalog'd op (plus 8 unrouted §7 migration ops and 2 read-ops that have policies but no command route). `uow::execute` calls `authority::authorize` before any transaction opens; unmapped operations fail closed (`unmapped_operation:<op>`).
- **Worker mount**: `apps/core/src/bin/core_worker.rs` → `jobs::standard_host` (`finance/jobs/compose.rs`): lanes `AutomationsDue`, `RevenueScheduleScan`, `RecurringScan`, `BankingImports`, `MigrationBackfill`; inbox `intercompany.v1` → `IcInbox`; outbox `intercompany` → `IcTransport`; JobBook ops `agent.automation.run`, `agent.eval.run`, `revenue.billing.execute`, `revenue.recognition.execute`, `projects.recurring.generate`, `migration.backfill.batch`.
- **Copilot/agent mount**: `POST /api/v1/copilot/tools/invoke` → `tools::invoke` → `sme_dispatch` → `finance::copilot::sme::invoke` (14 `sme.*` tools, gated by `capabilities::canonical_ctx` — fail-closed when the tenant is not canonical-activated). MCP: `POST /mcp` (HTTP) and the `ledgermind-mcp` stdio binary.
- **Test evidence**: which container suite drives the mounted router vs. the internal service layer.

## 1. Mounted surface totals (post-integration)

| Surface | Count | Where |
|---|---|---|
| `/api/v2/finance/commands/<op>` routes | 295 | `api/v2/domains/*.rs` (30 routers) |
| `/api/v2/finance/reads/<domain>/<name>` routes | 244 | `api/v2/domains/*.rs` READS table |
| Meta routes | 9 | `api/v2/meta.rs`: capabilities, outcomes×2, identity×5 |
| Core read-model routes | 7 | `api/v2/readmodels.rs`: `reads/core/{books,book,accounts,account,journals,book_head,...}` |
| Internal ops (catalog'd, no REST route by design) | 24 | `OPS`/`INVENTORY` `internal` state — reached via worker lanes, inbox/outbox, ingress adapters, work-item kinds, or a mounted parent command |
| Authorization policies | 329 | `commands/authority.rs` — one per catalog'd op |
| Worker lanes | 5 lanes + 1 inbox + 1 outbox + 6 JobBook ops | `finance/jobs/compose.rs` |
| Copilot `sme.*` tools | 14 | `copilot/tools.rs` + `capabilities.rs` (advertised + gated) |
| Legacy surfaces still mounted | full `/api/v1/*` table + 6 GraphQL queries + 8 mutations + `/ws/chat` | `api/mod.rs`, `graphql/mod.rs` — pending HC11 retirement |

Every mounted command runs the same wire: `wire::command` → `tenant_context` + `authorization::resolve_rest` → `uow::execute` (claim minting, idempotency receipts, effect derivation, audit). Every mounted read runs `read_tx` in a REPEATABLE READ READ ONLY transaction. Caps: `MAX_PAGE_LIMIT=200`, `MAX_BATCH_ITEMS=100`, `MAX_BODY_BYTES=256KB`. Headers: `x-entity-id`, `x-book-id`, `x-correlation-id`, `x-causation-id`.

## 2. Per-domain coverage table

Route sets below are abbreviated: `cmd: a, b, c` means `POST /api/v2/finance/commands/<domain>.{a,b,c}`; `reads(N)` means `GET /api/v2/finance/reads/<domain>/<name>` with N names (full lists in `ops.rs` READS table). `worker` marks ops executed by `core-worker` lanes/JobBook instead of HTTP; `meta` marks `api/v2/meta.rs` routes.

| domain | module | public path(s) | maturity | executable evidence (public path) | status |
|---|---|---|---|---|---|
| posting | finance/posting | cmd `journal.post`; reads(2) `get_journal, journal_lines`; meta outcomes | mounted_command | `api_v2_surface.rs::v2_typed_contracts_recovery_and_isolation`, `::v2_sme_money_in_journey` (POST → SUCCEEDED → outcome recovery) | REACHABLE |
| commands | finance/commands | reads(4) `get_receipt, read_receipt, list_effects, list_audit_for_command`; meta `outcomes/{op}/{key}`, `outcomes/by-id/{command_id}` | kernel + mounted_read | `api_v2_surface.rs` (outcome reads after journal.post); `commands_integration.rs` (legacy dispatch) | REACHABLE |
| authorization | finance/authorization | none by design — `authority::authorize` + `resolve_rest`/`resolve_mcp` execute inside every command/read | kernel | every v2 test passes through it; denial paths asserted in `finance_authorization.rs` (internal) | REACHABLE (kernel) |
| context | finance/context | reads(5) `active_primary_book, get_book, get_book_by_code, get_entity_profile, get_fiscal_period`; tenant_context resolved inside every command | kernel + mounted_read | none public-path | REACHABLE |
| identity | finance/identity | meta: `POST identity/organizations`, `POST identity/provision-company`, `GET identity/provisioning/{id}`, `POST .../resume`, `GET identity/entities`, `GET identity/entity` | mounted (meta) — INVENTORY rows say `internal`, which is stale (see §5) | none public-path | REACHABLE |
| books | finance/books | cmd×6 `initialize, secondary.create, map.create, map.activate, batch.post, adjustment.post`; reads(2) `active_map_for, get_map`; `books.leg.secondary` = internal, driven inside batch/initialize/adjustment UoW (`books/legs.rs`) | mounted_command | none public-path | REACHABLE |
| migration | finance/migration | cmd×6 `open, expand, verify, activate, rollback, resume`; worker lane `migration.backfill.batch` (self-claiming MigrationBackfill) | mounted_command — **partial**: 8 operator ops unrouted (§4.1) | none public-path | **REACHABLE (partial — see §4.1)** |
| jobs | finance/jobs | reads(2) `list_open, report_ambiguous`; the mount IS `core-worker` (books/claims/leases/heartbeats/dead-letters) | kernel + worker host | `worker_host.rs` (7 tests, drives `WorkerHost` API + readiness + dead-letters) | REACHABLE |
| evidence | finance/evidence | cmd×8 `register, link, append_version, verify_link, set_hold, redact, extraction.record, extraction.review`; reads(7) | mounted_command | none public-path | REACHABLE |
| workflow | finance/workflow | cmd×16 `policy.upsert_set, policy.activate, policy.evaluate, execute, preview.create, previews.expire_overdue, approvals.expire_overdue, approval.request/decide/revoke, workitem.*, dead_letter.resolve, workitems.sync_dead_letters`; reads(14) | mounted_command | none public-path | REACHABLE |
| commercial | finance/commercial | cmd×18 `party.create/update, contact.map, contacts.import, catalog.upsert, terms.upsert, document_series.upsert, account_role.map, beneficiary.register/revise, document.{draft,update,issue,void,correct,cancel_replace,discard,fulfill}`; reads(13); `party.duplicate_suspect`, `payment.reapproval_required` = work-item kinds raised inside mounted ops | mounted_command | `api_v2_surface.rs::v2_sme_money_in_journey` (party.create → document draft+issue) | REACHABLE |
| receivables | finance/receivables | cmd×9 `open_item.{materialize,promise,dispute,resolve_dispute,write_off,close}, allocation.{apply,reverse}, quote.convert`; reads(12) | mounted_command | `api_v2_surface.rs::v2_sme_money_in_journey` (materialize + allocation.apply) | REACHABLE |
| payables | finance/payables | cmd×13 `bill.{register,submit,decide,post,cancel,resolve_duplicate}, open_item.*, allocation.*`; reads(19) incl. `vendor_statement` | mounted_command | none public-path | REACHABLE |
| settlements | finance/settlements | cmd×14 `prepare, approve, release, payment.record/correct/reverse, receipt.record, refund.record, refund.apply, chargeback.record, unapplied.apply, allocation.reverse, corrections credit.apply/unwind`; reads(4) | mounted_command | `api_v2_surface.rs::v2_sme_money_in_journey` (payments.receipt.record) | REACHABLE |
| banking | finance/banking | cmd×5 `account.open, account.update, import.{stage,parse,commit}`; reads(1) `get_import`; worker `banking.import.process` (BankingImports lane, self-claiming) | mounted_command + worker | `api_v2_surface.rs::v2_sme_money_in_journey` (banking.account.open) | REACHABLE |
| reconciliation | finance/reconciliation | cmd×10 `session.open/close, candidates.generate, match.{commit,confirm,reject,reverse}, line.{park,ignore}, adjustment.record`; reads(9); `bank.statement_line` = ingress work-record kind produced by `banking.import.*` | mounted_command | none public-path | REACHABLE |
| integrations | finance/integrations | cmd×11 `psp.connection.{open,request_activation,activate}, psp.dispatch.{submit,attest,reconcile}, psp.settlement.{land,pull}, psp.webhook.receive, document_delivery.{dispatch,requeue}`; reads(12); `psp.webhook`, `document_delivery.{deliver,delivered}` = ingress/adapter kinds | mounted_command | none public-path | REACHABLE (connectors truthfully unregistered — §4.3) |
| reporting | finance/reporting | reads(6) `ar_aging, ap_aging, customer_statement, vendor_statement, money_snapshot, control_tie_out` | mounted_read | none public-path | REACHABLE |
| expenses | finance/expenses | cmd×11 `claim.{register,sync,submit,decide,post,cancel,void,resolve_duplicate}, card.clear, policy.{upsert,activate}`; reads(7) | mounted_command | none public-path | REACHABLE |
| procurement | finance/procurement | cmd×21 `requisition.*, po.*, receipt.{record,decide_tolerance}, match.*, budget.*`; reads(8); `procurement.match_tolerance` = TOLERANCE_ITEM_TYPE work-item kind | mounted_command | none public-path | REACHABLE |
| inventory | finance/inventory | cmd×14 `item.create/update, warehouse.create, location.create, receipt, issue, adjust, reserve, reservation.release, transfer.*, source_document.register, costing_policy.set`; reads(16) | mounted_command | none public-path | REACHABLE |
| projects | finance/projects | cmd×42 (project/budget/cost/milestone/time/commitment/rate_profile/rate_version/driver/cost_center/wip_policy/wip/allocation/recurring/pnl/entry.mark_billed); reads(20); worker `projects.recurring.generate` + RecurringScan lane | mounted_command + worker | none public-path | REACHABLE |
| fx | finance/fx | cmd×8 `rates.manual, rates.publish, revaluation.run/reverse, payment.record, receipt.record, allocation.reverse, unapplied.apply`; reads(14) | mounted_command | none public-path | REACHABLE |
| assets | finance/assets | cmd×13 `asset.{register,capitalize,impair,dispose}, lease.{register,activate,profile.create,profile.enable}, deferral.{register,settle}, schedule.revise, occurrence.{post,post_due}`; reads(3) | mounted_command | none public-path | REACHABLE |
| revenue | finance/revenue | cmd×10 `contract.{create,modify,activate,cancel,complete,position}, credit.issue, schedule.scan, billing.execute, recognition.execute`; reads(3); worker `revenue.billing.execute`, `revenue.recognition.execute` + RevenueScheduleScan lane | mounted_command + worker | none public-path | REACHABLE |
| intercompany | finance/intercompany | cmd×7 `operation.{prepare,commit,compensate,compensation_required,reconcile}, counterpart.{accept,reject}`; reads(2); `ic.*.v1`×5 = inbox contract `intercompany.v1` → `IcInbox`, outbox `intercompany` → `IcTransport` | mounted_command + worker inbox/outbox | none public-path | REACHABLE |
| consolidation | finance/consolidation | cmd×12 `group.{create,activate,archive}, member.{add,update,remove}, mapping.{put,retire}, elimination_rule.{create,retire,review}, run.execute`; reads(13) | mounted_command | none public-path | REACHABLE |
| close | finance/close | cmd×10 `definition.{create,revise,activate,retire}, run.open, period.{commit,reopen}, readiness.evaluate, signoff.record, evidence.attach`; reads(7) | mounted_command | none public-path | REACHABLE |
| controls | finance/controls | cmd×4 `definitions.register, evaluate, alerts.acknowledge, seed`; reads(4) | mounted_command | none public-path | REACHABLE |
| treasury | finance/treasury | cmd×7 `cash_accounts.declare, assumptions.{register,withdraw}, forecast.run, scenario.evaluate, suggestions.{propose,apply}`; reads(10) | mounted_command | none public-path | REACHABLE |
| temporal | finance/temporal | cmd×1 `snapshot.capture`; reads(6) `journal_lines, account_activity, list_manifests, get_manifest, coverage_report, lineage_drilldown` | mounted_command + mounted_read | none public-path | REACHABLE |
| simulation | finance/simulation | cmd×4 `scenario.{open,run,post,apply}`; reads(6); `app.simulation_run` = internal GUC-isolation flag op invoked inside `simulation.scenario.run` | mounted_command | none public-path | REACHABLE |
| extensions | finance/extensions | cmd×5 `packs.{register,activate,suspend}, config.{append,review}`; reads(4) | mounted_command | none public-path | REACHABLE |
| copilot_finance | finance/copilot | cmd×9 `automation.{register,activate,suspend,disable,cancel,import}, eval.{dataset.register,run.queue}, memory.record`; reads(9) under `copilot`; tool path: `POST /api/v1/copilot/tools/invoke` + `POST /mcp` dispatch 14 `sme.*` tools → `sme::invoke` (canonical-gated); worker: `agent.automation.run` (AutomationsDue lane enqueues, JobBook claims), `agent.eval.run` (claims → permanent FEATURE_UNAVAILABLE, §4.3); `agent.*_specialist`×4 = copilot restriction profiles selected via `agent.automation.register` payload | mounted_command + tool dispatch + worker | `finance_copilot_act_gate.rs` drives `act_gate::submit_journal` → journal.post (perimeter function, in-process); no public HTTP-path test | REACHABLE |

Row-level note — `agent.eval.run.queue` is mounted (enqueue path) while `agent.eval.run` is the worker-claimed execution op; the claim path is real, the model adapter is deliberately unbound (§4.3).

## 3. Write/read path cross-check (inventory `write_paths` W1–W8, `read_paths` R1–R6)

| path | status now | detail |
|---|---|---|
| W1 `POST /api/v1/journal-entries` | **ACTIVE_LEGACY — still mounted** | v2 replacement `journal.post` mounted + publicly proven. Scheduled for deletion at HC11 per retirement-manifest RM-01/RM-13 (REPLACE). |
| W2 GraphQL `book_manual_journal_entry` | **ACTIVE_LEGACY — still mounted** | `graphql/mod.rs`; replacement = `journal.post` (RM-*). |
| W3 copilot command gate (`tools/invoke` + MCP) | **still mounted; dispatch rewired** | post-HC06, copilot journal writes funnel through `finance::copilot::act_gate` → `journal.post` with bound approval; `sme.*` tools advertised on canonical tenants only. |
| W4 `POST /api/v1/tax/post` | **ACTIVE_LEGACY — still mounted** | no canonical tax domain exists (inventory marks tax/* "evaluate" — jurisdiction profiles remain truthfully unevaluated). HC11 must decide retire-vs-port; there is no v2 tax write. |
| W5 `POST /api/v1/accounts` upsert | **ACTIVE_LEGACY — still mounted; canonical op ABSENT** | RM-02 prescribes "canonical command with claim + receipt + audit" — no such op is in the v2 catalog. `chart_of_accounts` is read by `posting/bridge` + `books/legs` but written only by the legacy `ACCOUNT_UPSERT` projector (v1 upsert, tax posting, and the provisioning seed `identity/seed.rs` → `accounting::seed_starter_chart`). See §4.1. |
| W6 canonical journal posting | **MOUNTED** | `POST /api/v2/finance/commands/journal.post` — claim-required, approval-bound alternative, proven end-to-end. |
| W7 secondary book legs | **MOUNTED via parents** | `books.leg.secondary` (internal) executes inside `books.batch.post`/`initialize`/`adjustment.post` per treatment maps. |
| W8 GraphQL `override_ai_reconciliation` | **ACTIVE_LEGACY — still mounted** | replacement = `recon.*` command family (mounted). |
| R1 `/api/v1` accounting reads | **ACTIVE_LEGACY — still mounted** | replacements = `reads/core/*` + domain `reads/*` (mounted). |
| R2 GraphQL ledger reads | **ACTIVE_LEGACY — still mounted** | same replacements. |
| R3 `/api/v1/tax/report` | **ACTIVE_LEGACY — still mounted** | no canonical tax read; "evaluate" scope. |
| R4 copilot grounding/read tools | **still mounted; extended** | 14 `sme.*` read/preview tools now registered + advertised (canonical-gated). |
| R5 canonical book-journal reads | **MOUNTED** | `reads/core/{books,book,accounts,account,journals,book_head}` + `reads/posting/{get_journal,journal_lines}` + `reads/commands/*`. |
| R6 SME reports + previews | **MOUNTED + advertised** | `sme.*` tools (cash_movement, ar_aging, ap_aging, statements×2, unmatched_bank_items, open_items, document/bill/payment_status, preview_×4) — LM-PAR-05 closed at HC06. |

## 4. Gap list (payload for the controller)

### 4.1 TEST-ONLY — accepted ops with no public path

Exact list — each has a `POLICIES` entry and a `migration::service` implementation, but zero HTTP route, zero worker lane, zero tool binding; only `finance_migration.rs` invokes it via `service::*` calls:

| op | module | what it is |
|---|---|---|
| `migration.preflight` | finance/migration | §7 operator chain step — preflight checks before quiesce |
| `migration.quiesce` | finance/migration | source-quiesce fence step |
| `migration.backup` | finance/migration | backup artifact step (§7 fenced chain) |
| `migration.rehearse_restore` | finance/migration | restore-rehearsal step |
| `migration.external_scan` | finance/migration | parked/in-flight provider effect + quarantined inbox scan (`external.rs` — reports, never re-sends) |
| `migration.approve` | finance/migration | the §7 human-approval step that VERIFIED→ACTIVATED requires when the fenced spec is selected |
| `migration.postcheck` | finance/migration | post-activation verification |
| `migration.status` | finance/migration | operator status read over `migration_operations` |
| `migration.list_operations` | finance/migration | operation listing (not even a POLICIES entry) |

Consequence: the fenced §7 chain (DISCOVERED→…→APPROVED→CANONICAL_ACTIVE with backup/rehearse) **cannot be driven over any public surface** — only the bare chain `open → expand → verify → activate` (+ `rollback`, `resume`, worker `backfill.batch`) is mounted. `transition.rs` keeps the `VERIFIED→ACTIVATED` edge so the bare chain works, but HANDOFF §8's rehearsal promise (quiesce window, backup, rehearse-restore, external scan, approval) has no operator surface. Options for HC11/controller: mount these 9 as v2 commands behind `migration:operate`, or accept-and-document a narrower public chain.

Also TEST-ONLY-adjacent (capability-level gap, different kind):

- **`chart_of_accounts` post-provisioning writes** — the accepted account-master write (W5) exists publicly only as legacy `POST /api/v1/accounts`; no canonical command exists (RM-02's prescribed replacement was never surfaced). Reachable today via legacy; becomes a gap the day HC11 deletes v1 unless RM-02 lands first or the deletion is sequenced with an account-CRUD op.

### 4.2 REACHABLE but no public-path executable evidence

Domains mounted on `/api/v2/finance/*` with zero test that drives the mounted router for that domain — their suites exercise `service::*`/`uow::execute` in-process (`finance_*.rs`), which proves the domain logic but not the public path. List: **books, migration (mounted 6), jobs, evidence, workflow, payables, reconciliation, integrations, reporting, expenses, procurement, inventory, projects, fx, assets, revenue, intercompany, consolidation, close, controls, treasury, temporal, simulation, extensions, copilot_finance, identity, context, commands reads** — i.e. everything except the journey set in §2 (posting, commercial, receivables, settlements, banking.account.open, meta/outcomes, core readmodels, `reads/context` is also unexercised publicly). The mount itself is proven generically by `infrastructure_gate.rs::mounted_server_surface` (real router oneshot: v2 CORS/method allowlist on `/api/v2/finance/commands/journal.post`, 401 posture, `/health`), and `api_v2_surface.rs` proves the wire on the ops it drives — the domain handlers share one generated dispatch, so "the mount works" is covered; "this op's payload path works over HTTP" is not, per domain.

### 4.3 Truthfully disabled (accepted posture — not gaps, recorded to prevent softening)

- `agent.eval.run`: worker claims then dead-letters permanent with `eval_model_unbound` — `UnboundModelAdapter` in `compose.rs`; no LM provider is bound for evals. Public path exists (`agent.eval.run.queue`), execution is honestly unavailable.
- Effect connectors: `jobs::standard_host` registers **zero** effect connectors — `psp.dispatch.*`/`document_delivery.*`/`ic` effects stay APPROVED until a connector is registered or parked via `FINANCE_WORKER_DISABLED_CONNECTORS`. The only PSP connector in-tree is the scripted sandbox one. No live-provider claims.
- Jurisdiction/accounting profiles (tax packs, `/api/v1/tax/*`): remain on the legacy lane marked "evaluate" — no canonical tax domain and none claimed.
- `agent.*_specialist` ops are copilot restriction profiles (`profiles.rs`), not endpoints — catalogued `internal` by design.

## 5. Doc-vs-code discrepancies found

1. **`ops.rs` `INVENTORY` marks `create_organization` and `provision_company` as `internal`/`worker_job_or_bridge_internal`** — they are actually publicly mounted: `POST /api/v2/finance/identity/organizations` and `POST /api/v2/finance/identity/provision-company` (`meta.rs:359–367`). The generated table predates the meta mount; identity is REACHABLE, not internal.
2. **`INVENTORY` omits the 5 `banking.*` commands** (`account.open/update`, `import.stage/parse/commit`) — they are mounted (`domains/banking.rs`, in `OPS`) but absent from the 316-row INVENTORY snapshot; banking is fully REACHABLE. (The table's own `banking.import.process` internal row is correct — the worker lane still exists alongside the new manual import commands.)
3. **`inventory.json` baseline mounts (`CANONICAL_UNMOUNTED`, `copilot_finance` "hidden from registry", `jobs` "no host")** are all stale by construction — this document supersedes them; call it out so no HC11 reviewer re-reads baseline state as current.
4. **`HANDOFF §8` promises the §7 fenced migration chain**; only the bare chain is mounted (§4.1) — the docs describe a wider operator surface than the router exposes.

## 6. Reproduction

```bash
# route tables actually registered
rg -o '"(/api/v2/finance/[^"]+)"' apps/core/src/api/v2/{domains,meta.rs,readmodels.rs}* 2>/dev/null | sort -u

# authoritative catalog
rg 'static (OPS|INTERNAL|INVENTORY|READS)' apps/core/src/api/v2/ops.rs   # 319 / 24 / 316 / 244

# authorization coverage: every OPS name resolves a policy (329 entries, table is sorted + unique per in-file tests)
rg 'pub fn policy_for' apps/core/src/finance/commands/authority.rs

# worker mount
sed -n '1,60p' apps/core/src/finance/jobs/compose.rs; sed -n '1,80p' apps/core/src/bin/core_worker.rs

# proof the migration ops have no route: zero hits outside finance/migration + tests
rg 'migration\.(preflight|quiesce|backup|rehearse_restore|approve|postcheck|external_scan|status)\b' \
   apps/core/src/api apps/core/src/bin apps/core/src/local
```

No code changed in this lane. Counts were derived by parsing the generated tables and route literals on `a433534`; if the generator re-runs after HC10 remediation, regenerate this table rather than editing entries by hand.
