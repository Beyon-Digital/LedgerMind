# Payments, onboarding, workbench actions and webhooks: tasks

Order: spec, then sixteen slices, each its own branch off `main`, merged in order. Local gate before every push: `CARGO_INCREMENTAL=0 cargo test` from `apps/core`, the slice's DB tests against a private Postgres, both clippy invocations with `-D warnings`, and for web slices `npx turbo run lint --filter=@finops/web` at zero warnings, typecheck, tests, prettier, the token check and screenshots at 375px and 1280px in light and dark. Container suite through `scripts/run-suite-counted.py` where Docker is available; record the result in the pull request. Push only when the owner says so. Tick a box only with its proof. Migration numbers are taken at build time; every new table goes on the `schema_diff.rs` extra-table list; every new command gets sorted rows in `commands/authority.rs` and `copilot/reach/decisions.rs`, a regenerated `reach/catalog.txt`, and an entry in the `new_commands_are_registered_once` unit test. Every property test is a proptest of at least 100 cases whose docstring cites "Property N … Validates: Requirements X.Y".

- [ ] 0. Spec (requirements, design, tasks) reviewed by the owner, including the defaults D1 to D25 in design section 2 and the review resolutions in design section 0.

## Stream 4: payments

- [ ] 1. S1, bank file formats (1.10, 1.11)
  - [ ] 1.1 `finance/settlements/files/format.rs`: parse `PAYMENT_FILE` row payloads into `FileFormat`; closed column vocabulary; mode thresholds and limits; length limits and transliteration.
  - [ ] 1.2 `pain001.rs` (`pain.001.001.03`, `MsgId` and `CreDtTm` as inputs never from the clock, `CtrlSum`, `NbOfTxs`, escaping writer with no `ocr`-feature dependency) and `delimited.rs` (formula-guarded CSV); lines sorted by `line_id`; `WRITER_VERSION` constant.
  - [ ] 1.3 `validate.rs`: IFSC, account shape, whole minor units.
  - [ ] 1.4 India pack `payments.bankfile.in` (capability `ReturnPreparation`) seeded through the extension registry beside the tax seeds.
  - [ ] 1.5 Property 5 unit proptest (both formats, pinned headers, 256 cases); pack activation case in `tests/payment_runs_db.rs`.

- [ ] 2. S2, payment runs backend (1.1 to 1.9, 1.12 to 1.15, 1.17 to 1.19, 10.1 to 10.4)
  - [ ] 2.1 `finance/commands/child.rs`: `derive(inv, operation, leg_key, payload)` per design 3.0 (key `<outer>#<leg>`, `command_identity`, causation = outer command id, no claim or approval); unit tests for determinism and distinctness.
  - [ ] 2.2 Migration `payment_runs`: `payment_runs` (with `funding_secret_ref`), `payment_run_lines` (with pinned `beneficiary_revision` and `beneficiary_secret_ref`), `payment_run_events`, `payment_run_exports` (with `format_snapshot`, `writer_version`, `msg_id`, `file_created_at`); widen `payment_intents` connector and lifecycle CHECKs and `payment_intent_events.kind`; replace the lifecycle edge function. Migration `bank_account_secret_ref`. No reservation table.
  - [ ] 2.3 `finance/settlements/reservations.rs`: `reserved` (derived from live intents' pinned targets, liveness per D22 joined to `approvals`) and `guard_clear`; called from `intents::prepare`, `payables::allocations::apply` (new `reservation_holder` on the spec), `payables::lifecycle::{write_off,close}`, `commercial::documents::corrections::{void_document,cancel_replace}` for payable kinds; `settlements::payments::record` passes the releasing intent.
  - [ ] 2.4 `intents.rs`: `FILE` arm in `release` and a shared binding helper; `payments.release` refuses `FILE`; `approve` gains internal `via_run` and refuses `FILE` from `payments.approve`; `cancel` for `PREPARED`/`APPROVED`. `workflow/approval.rs`: crate-internal `revoke_for_source` (source-bound, resolves work items).
  - [ ] 2.5 `banking.account.store_details` route (seal own account and IFSC, fingerprint-only envelope).
  - [ ] 2.6 `finance/settlements/runs/`: commands `payments.run.{create,revise,prepare,approve,export,download,record_outcome,cancel}` and `payments.intent.cancel`, every per-line write under a child invocation; `files_io.rs` as the only `vault::open` caller (prepare, export, download) reading pinned references; export refuses `funding_details_changed`, cancels and revokes left-out lines; reads `payments/list_runs`, `payments/get_run`; single-payment queue read excludes `FILE` intents; download route runs `payments.run.download` before building bytes and refuses on digest mismatch.
  - [ ] 2.7 `act_gate::is_floor_operation` covers `payments.run.export`; `act_gate::excluded_reason` covers `payments.run.approve`, `payments.run.record_outcome`, `payments.run.download`, `banking.account.store_details`; reach rows (export `Floor`; those four `Exclude`; rest `Always`); ADR-0011 amendment note for owner sign-off (D2).
  - [ ] 2.8 Tests: Properties 1, 2 (concurrent, every clearing path, approval expiry), 3, 4, 6, 7, 8, 27 in `tests/payment_runs_db.rs` and `tests-container/tests/payment_runs.rs`; `copilot_evals.rs` cases for allow-all, review-everything and deny on run commands; `finance_settlements.rs`, `finance_provider_payments.rs`, `finance_payables.rs`, `finance_fx.rs`, `finance_treasury.rs` green.

- [ ] 3. S3, payment runs UI (1.12, 1.16, 1.18, 1.19)
  - [ ] 3.1 Payment runs section on `PaymentsPage`; new run page; run page with state- and role-specific primary action.
  - [ ] 3.2 Funding details dialog (number cleared from state after submit).
  - [ ] 3.3 Export confirm dialog, download, record results per line and in bulk.
  - [ ] 3.4 `ApprovePage` no longer lists run lines; "Cancel payment" on a single intent; refusal sentences for `in_payment_file` and `reserved_by_intent`.
  - [ ] 3.5 Web tests per state and role, refusal mapping; screenshots and spec checklist.

- [ ] 4. S4, cross-currency allocation backend (2.1 to 2.5, 2.7, 2.8)
  - [ ] 4.1 Migration `cross_currency_allocations` (`fx_cross_allocations` with append-only guard; `FX_CROSS` added to both settlement-source kind CHECKs).
  - [ ] 4.2 `finance/fx/cross.rs`: validation (with `guard_clear` on AP items), settlement valuation at the park rate, item relief by `carry::proportional_clear` with a SETTLE conversion leg, fixed tolerance constant, `FX_CROSS` source plus APPLY event through internal `apply_cross` entry points, journal, link row.
  - [ ] 4.3 `fx.allocation.reverse` mirrors a linked allocation (REVERT leg, source residual, journal mirror); both generic reverse primitives refuse `FX_CROSS`; receipt and payment reversal refuse while a link stands; existing `currency_mismatch` refusals point to the new command.
  - [ ] 4.4 Read `fx/preview_cross_apply`; command `fx.allocation.cross_apply` registered (`Always`).
  - [ ] 4.5 Tests: Property 9 (unit proptest plus DB, with prior revaluations), Properties 10 and 11 (every generic path refused) in `tests/cross_currency_db.rs` and `tests-container/tests/cross_currency.rs`; `finance_fx.rs`, `finance_receivables.rs`, `finance_payables.rs` green.

- [ ] 5. S5, cross-currency allocation UI (2.6)
  - [ ] 5.1 "Apply across currencies" dialog from receipts, payments and foreign-currency open items, driven by the preview read.
  - [ ] 5.2 Web tests (preview figures as sent, tolerance acknowledgement, refusals); screenshots and spec checklist.

## Stream 5: guided onboarding

Refreshed 25 December 2026 (see the notes in requirements 3, 5 and 6 and design 3.3 to 3.5a): roles and series come from workspace defaults, opening balances are posted in one step, the checklist stores no progress, and firm templates are added. Web screens are built later from the client file.

- [x] 6. S6, country starter chart (3.1, 3.2, 3.4, 3.5)
  - [x] 6.1 `accounting/charts/{generic,in}.json` and `accounting/charts.rs`; `seed_starter_chart` takes the country; both call sites pass it.
  - [x] 6.2 `finance/accounts/chart_plan.rs`: the pure planner (three policies), `apply` under the chart lock, `digest`; migration `m20261225_000419_chart_account_parents`.
  - [x] 6.3 Read `setup/starter_chart`; command `setup.chart.apply_starter` (`Always`).
  - [x] 6.4 Tests: Properties 12 and 13 in `tests/onboarding_props.rs`; DB cases in `tests/onboarding_db.rs`; `workspace_defaults_db.rs` green.

- [x] 7. S7, chart import (4.1 to 4.4)
  - [x] 7.1 `finance/accounts/import.rs`: CSV reader by column name, preview, `core.accounts.import_csv` bound to the previewed digest (`Always`); read `accounts/preview_import`.
  - [x] 7.2 Tests: Property 14 in `tests/onboarding_props.rs`; DB cases in `tests/onboarding_db.rs`.

- [x] 8. S8, opening balances (5.1 to 5.8)
  - [x] 8.1 Migration `m20261225_000420_opening_balances` (`opening_batches`, `opening_batch_lines`, `opening_batch_items`, guards).
  - [x] 8.2 `finance/setup/opening.rs`: pure `check`, `journal_lines` and `resulting_balances`; `setup.opening.post` (documents under child invocations, then the journal); `setup.opening.reverse` (in-use refusal, voids, mirror journal); reads `setup/preview_opening` and `setup/opening`.
  - [x] 8.3 Tests: Property 15 in `tests/onboarding_props.rs`; Properties 16 and 28 and the refusal cases in `tests/onboarding_db.rs`.

- [ ] 9. S9, setup checklist, firm templates and the client (6.1 to 6.4, 11.1 to 11.5)
  - [x] 9.1 `finance/setup/checklist.rs` (pure `derive`, read `setup/checklist` with Needs you rows); `finance/setup/choices.rs`, migration `m20261225_000421_setup_choices`, command `setup.checklist.choose`.
  - [x] 9.2 Catalog migration `m20261225_000029_firm_templates`; `firm_templates/{mod,http}.rs` (save, replace, archive, list, read; membership through `firms::firm_role` and `firms::clients`).
  - [x] 9.3 `finance/setup/template.rs`: command `setup.template.apply`, read `setup/chart_template`.
  - [x] 9.4 Tests: Properties 17 and 29 in `tests/onboarding_props.rs`; DB cases in `tests/onboarding_db.rs`.
  - [x] 9.5 `packages/api-client/src/onboarding.ts` with `onboarding.test.ts`, exported from `index.ts`.
  - [ ] 9.6 Web screens for sections 3 to 6 and 11 (another session, from the client file).

## Stream 6: workbench actions and journal reversal

- [ ] 10. S10, journal reversal (7.1 to 7.5)
  - [ ] 10.1 Migration `journal_reversal_unique`.
  - [ ] 10.2 `finance/posting/reverse.rs` (primary book only; manual test by `journal.post` receipt; owner naming from lane link tables including `opening_batches`; once-only); bridge accepts `journal.reverse`; wire handler mints a claim; `get_journal` returns `reversed_by`; command registered (`Always`).
  - [ ] 10.3 Web "Reverse journal" dialog and reversal links on `JournalDetailPage`.
  - [ ] 10.4 Tests: Property 18 (including opening and secondary-adjustment journals refused) in `tests/journal_reversal_db.rs` and `tests-container/tests/journal_reversal.rs`; golden parity and `finance_posting.rs` green; web tests; screenshots and spec checklist.

- [ ] 11. S11, assets actions (8.1, 8.5, 8.6)
  - [ ] 11.1 Reads `assets/list_assets`, `assets/list_deferrals` with a DB test.
  - [ ] 11.2 Shared `features/workbench/ActionDialog.tsx`; web test `ActionDialog sends one key per open`.
  - [ ] 11.3 Asset and deferral actions on `AssetsPage`; Property 19 DB proptest over the asset commands; web tests; screenshots and spec checklist.

- [ ] 12. S12, treasury and group actions (8.2, 8.3, 8.5, 8.6)
  - [ ] 12.1 Treasury actions; Property 19 extended to treasury commands; web tests.
  - [ ] 12.2 Group actions including the different-reviewer rule; Property 19 extended to consolidation commands; web tests; screenshots and spec checklist.

- [ ] 13. S13, automations actions (8.4, 8.5)
  - [ ] 13.1 Automation actions on `AutomationsPage`; Property 19 extended to automation commands; web tests.
  - [ ] 13.2 Eval case proving `agent.automation.*` stays refused for AI calls; screenshots and spec checklist.

## Stream 7: outbound webhooks

- [ ] 14. S14, webhook endpoints and staging (9.1, 9.3, 9.5, 9.8, 9.9, 9.10)
  - [ ] 14.1 Migration `outbound_webhooks` (`webhook_endpoints`, `webhook_endpoint_events`, `webhook_secrets`, `webhook_deliveries`, `webhook_delivery_attempts`).
  - [ ] 14.2 `finance/webhooks/{catalog,payload,endpoints,secrets,stage,deliveries}.rs`; staging hook in `uow::execute` on `OutcomeKind::Succeeded` only, writing `webhook_deliveries` (no outbox); `hmac` exact pin in `Cargo.toml`.
  - [ ] 14.3 Dedicated create and rotate routes (secret returned once); commands update, pause, resume, disable (cancels pending deliveries), test, delivery redeliver; reads; `excluded_reason` gains `webhooks.`; reach rows `Exclude`.
  - [ ] 14.4 Tests: Properties 20, 24, 25, 26 in `tests/webhooks_db.rs` and `tests-container/tests/webhooks.rs`.

- [ ] 15. S15, webhook delivery lane (9.2, 9.4, 9.6, 9.7)
  - [ ] 15.1 `admin::net::post_strict` (no local exception, pinning, no redirects, 10 s, capped body).
  - [ ] 15.2 `finance/webhooks/{lane,sign,schedule}.rs`: `WebhookDeliveries` `PerEntityLane` (claim under lease in one tenant transaction, POST outside any transaction, fenced finalize in another); D17 schedule with deterministic jitter; paused endpoints not claimed; dead → work item and auto-pause at 3; registered in `finance/jobs/compose.rs` beside `BankingImports`.
  - [ ] 15.3 Tests: Property 21 and Property 23 (unit proptests), Property 22 against an in-process receiver with an injected clock in the container suite.

- [ ] 16. S16, webhooks UI (9.11)
  - [ ] 16.1 Settings "Webhooks" section, add endpoint dialog, one-time secret panel, row actions, deliveries drawer with next attempt time and redeliver.
  - [ ] 16.2 Web tests (secret cleared from state on close, every action); screenshots and spec checklist.

- [ ] 17. Phase check: the end-to-end scenario in a browser against a local stack: new India workspace → setup checklist → import chart → add bank account with funding details → enable GST → commit opening balances (trial balance plus two open bills) → create, prepare, approve (second person), export and download a payment run → try to pay one exported bill by hand (refused, `in_payment_file`) → record one line paid and one returned → apply a USD receipt to an INR invoice across currencies → try `receivables.allocation.reverse` on it (refused) and reverse it through `fx.allocation.reverse` → reverse a manual journal → webhook endpoint receives `payment_run.exported` and `payment.recorded`, signed and verified, including after a receiver outage of several minutes.

## Progress log

- 2026-12-25, S6 (country starter chart). Stream 5 of the spec refreshed against the tree (requirements 3 to 6, new section 11; design 3.3 to 3.5a; Properties 12 to 17, 28 and 29; slices S6 to S9): roles and series now come from workspace defaults, so the role half of the old S6 is withdrawn. Built: `accounting/charts/{generic,in}.json` with `accounting/charts.rs`; `seed_starter_chart` takes the country at both provisioning call sites; the chart planner `finance/accounts/chart_plan.rs` and the parent table (`m20261225_000419_chart_account_parents`, on the `schema_diff.rs` list); read `setup/starter_chart` and command `setup.chart.apply_starter` (`journal:post` or `entity:manage`, `Always`) mounted from `api/v2/suite/onboarding.rs`, which `scripts/gen-copilot-reads.py` now reads. Proof: Properties 12 and 13 (`tests/onboarding_props.rs`, 256 cases each) and three database cases in `tests/onboarding_db.rs` (India chart at provisioning, generic chart elsewhere, on-request apply keeping an account with entries), run against a private Postgres 16. The container suite was not run here (no Docker access to it from this session); no container wrapper for `onboarding_db.rs` was added.
- 2026-12-25, S7 (chart import). Built: `finance/accounts/import.rs` (CSV reader that finds code, name, type and parent by column name; preview; `core.accounts.import_csv`, `journal:post`, `Always`, bound to the previewed plan's digest and to the file's SHA-256, refusing `import_has_invalid_rows:<n>` and `preview_out_of_date`); read `accounts/preview_import` (POST). The planner gained two checks found while writing Property 14: a row that retypes an account cannot strand an account grouped under it, and a row that says nothing about its parent is still checked against the parent it keeps. A file is at most 60 KB because it travels in a command payload (requirement 4.4 updated). Proof: Property 14 (`tests/onboarding_props.rs`, 256 cases) and one database case walking a bad file, a stale preview, the import, a re-import and a file without a parent column.
- 2026-12-25, S8 (opening balances). Built: migration `m20261225_000420_opening_balances` (three tables on the `schema_diff.rs` list, guarded so a batch only moves from `POSTED` to `REVERSED`); `finance/setup/opening.rs` with the pure `check`, `journal_lines` and `resulting_balances`, `setup.opening.post` (each open item issued as a real invoice or bill under its own child invocation against Opening balance equity with no tax, then one journal for the trial balance with the control balances booked to that account) and `setup.opening.reverse` (refused while any opening item has moved; voids every document, posts the journal's mirror on the batch's own date); reads `setup/preview_opening` (POST) and `setup/opening`. Both commands are `Always`. Decisions where the earlier draft differed are in requirement 5's note: no saved draft, the whole trial balance including the control accounts, refusal instead of a balancing figure, functional currency only, numbers from the workspace's own series (a second active series would make every ordinary issue ambiguous). A batch has to fit a 64 KiB command payload, about 300 lines with 250 open items. Proof: Property 15 (`tests/onboarding_props.rs`, 256 cases), Properties 16 and 28 (`tests/onboarding_db.rs`, 100 generated batches each against a private Postgres 16) and one database case for the refusals (out of balance, not reconciled, a second batch, `journal.reverse` on the opening journal, reversal after a customer paid). Not proven here: the capability refusals of 5.7 with a second, lesser member, and fault injection inside the transaction.
- 2026-12-25, S9 part 1 (setup checklist). Built: `finance/setup/checklist.rs` (facts read from the books, pure `derive`, read `setup/checklist` returning the six items and the open ones as Needs you rows); `finance/setup/choices.rs` with migration `m20261225_000421_setup_choices` (on the `schema_diff.rs` list) and command `setup.checklist.choose` (`journal:post` or `entity:manage`, `Always`). Nothing records that a person saw or dismissed an item; opening balances are `skipped` when the books carry entries of their own. "Company details" is the entity's legal name, country and currency, which provisioning always sets, because the books hold no other company profile yet. Proof: Property 17 (`tests/onboarding_props.rs`, 512 cases) and one database case walking a workspace from new to complete, including the opening invoice that is not a first invoice and the reversed batch that reopens the step.
- 2026-12-25, S9 part 2 (firm templates). Built: catalog migration `m20261225_000029_firm_templates` (`firm_templates` and the append-only `firm_template_events`); `apps/core/src/firm_templates/` (save, replace with `expected_version`, archive, list and read; who is in the firm and which workspaces are its clients come from `firms::firm_role` and `firms::clients`, and the firm module is unchanged) with routes under `/api/v2/firm/firms/{firm}/templates`; command `setup.template.apply` in the client's workspace (`journal:post` or `entity:manage`, `Always`; chart planner policy `ReplaceUnused`, then the template's setup choices, one transaction, receipt naming firm, template and version); read `setup/chart_template`. A firm's people hold at most FINANCE_MANAGER in a client, which has no `entity:manage`, so the starter chart, setup choices and template commands accept `journal:post` as well. Proof: Property 29 (`tests/onboarding_props.rs`, 256 cases) and one database case (who may save, a looped chart refused in words, version conflict, apply refused to the owner, to an unassigned member and after archive, apply by an assigned member keeping accounts with entries, choices and checklist, export and re-save).
- 2026-12-25, S9 part 3 (client). Built: `packages/api-client/src/onboarding.ts` (types for every read and command of sections 3 to 6 and 11, `onboardingApi` with the workspace calls under `/api/v2/finance` and the template calls under `/api/v2/firm`, and the pure helpers `openingTotals`, `canImportChart`, `chartTypeLabel` and `commandResult`), `onboarding.test.ts` (12 tests) and one export block at the end of `index.ts`. Task 9 stays open for 9.6, the web screens, which another session builds from this file.
