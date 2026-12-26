# Outbound email, sales documents and reports: tasks

Order: spec, then seventeen slices, each its own branch off `main` and its own pull request, merged in the order below. Local gate before every push: from `apps/core`, `CARGO_INCREMENTAL=0 cargo test`, both `cargo clippy … -- -D warnings` runs, `scripts/run-suite-counted.py` where Docker is available (record when it is not), DB cases on a private Postgres through `LEDGERMIND_TEST_PG_HOST`; for web and mobile, lint at zero warnings, tsc, prettier, tests, the spec token check (`rg -n '#[0-9a-fA-F]{3,8}\b|-\[(#|\d)[^\]]*\]' src --glob '!*.css'` returns nothing) and screenshots at 375px and 1280px in light and dark. Tick a box only with its proof. Every slice that adds a command also adds its authority row (sorted), its reach row (sorted) and regenerates `reach/catalog.txt`; every slice that adds a table appends it to `tests-container/tests/schema_diff.rs`. Every slice whose code touches a new table from an existing shared path follows "Schema presence on shared paths" in `design.md` and adds the absent-table test for that call site. Owner decisions are listed in `design.md`; the defaults below are what gets built unless the owner says otherwise.

- [ ] 0. Spec (requirements, design, tasks) reviewed by the owner, including the 19 default decisions and the review resolutions.
  - [x] Refreshed for the mail gateway, links and two decimals (25 December 2026).

## Stream 1: outbound email

- [ ] S1. Mail through the gateway, never the internal artifact (1.1 to 1.6) — the transport and `DeliveryPass` exist; the rest lands with S5
  - [ ] `delivery_messages` pinned at dispatch; the worker parks an unpinned intent for a customer-facing adapter.
  - [ ] Refusals when the gateway, `PUBLIC_APP_URL` or `DOCUMENT_LINK_SECRET` is unset.

- [x] S2. At most once — replaced: the gateway dedupes on `key`, so no send marker or resend acknowledgement is needed (design refresh)

- [ ] S3. Sender profile and presentation facts (2.1 to 2.3)
  - [ ] Migration `document_presentation` (`sender_logos`, `sender_profile_revisions`, `commercial_document_presentation`); schema_diff list.
  - [ ] `commercial.sender_profile.save` (`entity:manage`, reach `Exclude`), `commercial.document.capture_presentation` (`invoice:issue`, reach `Always`); capture in `issue_document` behind the probe.
  - [ ] Reads for the profile, its history and the gaps a draft would record.
  - [ ] Tests: Property 6 (DB).

- [ ] S4. PDF and printed amounts (2.4 to 2.7, ADR-0019)
  - [ ] `render::format_money_printed`, `documents_out/printed.rs`.
  - [ ] `documents_out/pdf/`: Inter subset, page writer, document and statement templates; crate choice in the Progress Log.
  - [ ] Migration `customer_statements`; `receivables.statement.prepare`.
  - [ ] `GET reads/commercial/document_pdf` and `reads/receivables/statement_pdf`.
  - [ ] Tests: Property 7, Property 8, Property 25, Property 26.

- [ ] S4b. Document links and the customer page (14.1 to 14.7)
  - [ ] Migration `document_links` (`document_links`, `document_link_views`).
  - [ ] `commercial.document_link.create | revoke`; public JSON, PDF; rate limit and headers.
  - [ ] Tests: Property 27 (unit), Property 28 (DB).

- [ ] S5. Send, download and history on screen (2.2 warning, 2.7, 2.9, 2.10)
  - [ ] Backend: `document_delivery.dispatch` and `requeue` pin the message and link; the worker sends it; Property 23 and Property 24.
  - [ ] Read `integrations/list_document_deliveries` with link views.
  - [ ] `features/sales/`: `SendDocumentDialog`, `DeliveryHistory`, `DownloadPdfButton` (capture then retry), `EmailNotConfiguredNotice`, `MissingFactsNotice`.
  - [ ] Settings: sender profile section.
  - [ ] Invoice detail, issue step and issued page wired; replace the "Issuing does not email the customer" copy with configuration-true text.
  - [ ] Tests: every state including not configured, needs a decision and not sent; the resend acknowledgement; DB test for the read; screenshots.

- [ ] S6. Email preferences, manual reminders and send-time checks (1.10b-c, 3.1 to 3.5)
  - [ ] Migration `email_preferences_and_notices` (`party_email_preferences`, `party_email_blocked` with the survivor opt-in rule, `dunning_notices` with `intent_id` index); schema_diff list.
  - [ ] `commercial.party.email_preference.set` (`party:write`, reach `Exclude`, records on `resolve_party`).
  - [ ] Opt-out refusal in dispatch and requeue; the public unsubscribe; cancel in `worker::prepare` for opt-out and for reminders no longer due (`rows::mark_cancelled`, job completed, no work item); schema probes.
  - [ ] `receivables.reminder.send` (`invoice:issue`, reach `Always`): server-derived local date, header-first locking, reminder message with escaping, invoice link, pinned open amount.
  - [ ] `act_gate::excluded_reason` prefixes (owner decision 15); reach coverage stays green.
  - [ ] Reads `commercial/get_email_preferences` (with inherited source), `receivables/list_dunning_notices`.
  - [ ] Web: party record Email section (inherited block, opt-in on survivor); Send reminder dialog on the invoice.
  - [ ] Tests: Property 9, Property 24 (DB); reminder dedupe per local date and refusals; absent-table tests; reminder and void on two connections do not deadlock; web tests; screenshots.

- [ ] S7. Dunning schedule (4.1 to 4.7)
  - [ ] Migration `dunning_policies` (`dunning_policy_revisions`, `dunning_policy_activations`); schema_diff list.
  - [ ] Commands `receivables.dunning.policy.save | activate | deactivate` (`entity:manage`, reach `Exclude`).
  - [ ] Pure `receivables::dunning::select`.
  - [ ] Internal `receivables.dunning.run` (worker principal only, not mounted, `suite::INTERNAL` in the capability report, reach `NotForModel`, in `excluded_reason`): pages keyed `worker:dunning:<entity>:<date>:<page>`, notices as cursor, header-first locking, savepoint per item with `SKIPPED send_failed:<reason>`.
  - [ ] `ReceivablesDunning` lane (does nothing while mail is not configured; after the send hour in the entity timezone; pages until none eligible).
  - [ ] Reads `receivables/get_dunning_policy`; notices by party and by invoice.
  - [ ] Web: reminders settings with the default ladder, inactive until turned on; today's preview; notices on invoice and party.
  - [ ] Tests: Property 10 (unit); Property 11 (DB); `tests-container/tests/finance_dunning.rs` with Mailpit across a gap of days, including a name the font cannot draw; non-worker principal refused; no route; AI origin refused by the gate.

## Stream 2: sales documents

- [ ] S8. Numbering and quotes (5.1 to 5.6)
  - [ ] Reads `commercial/list_document_series`, `commercial/list_quotes`; pure `quote_status` in Rust and TypeScript with the shared fixture.
  - [ ] `numbering_scope_unsupported` guard in `upsert_series` and `fiscal_year_key`.
  - [ ] `receivables/conversions.rs`: invoice draft `due_date: None`.
  - [ ] `NumberingSeriesDialog` (continuous default) with the India warning at prefix length plus seven digits.
  - [ ] Extract `LineEditor` from `InvoiceNewPage.tsx`; quotes list, editor, detail (issue, send, PDF, convert, void); routes and nav.
  - [ ] Tests: Property 12 (Rust); shared fixture test (Rust and vitest); DB tests for both reads, the scope guard and terms-based due date after conversion; web tests; browser run: series, quote, send, convert, issue.

- [ ] S9. Credit notes (6.1 to 6.6)
  - [ ] Over-credit guard in `corrections.rs` and the credit-note issue path (`credit_exceeds_original`, `credit_line_exceeds`).
  - [ ] Reads `commercial/list_credit_notes`, `commercial/credit_remaining`.
  - [ ] Web: list, partial and independent flows, apply dialog over `corrections.credit.apply`, detail with PDF and send; link from `InvoiceChangeDialog`.
  - [ ] Tests: Property 13 (DB, including concurrent issues); existing correction suites green; web tests; screenshots.

- [ ] S10. Recurring invoices (7.1 to 7.5)
  - [ ] Reads `projects/list_recurring_templates`, `projects/list_recurring_occurrences`; `recurring_template_id` on `list_headers`.
  - [ ] Line carry-through and validation in `projects/recurring.rs`.
  - [ ] Web: recurring list, editor, detail; suspend, resume, cancel with confirmations; recurring badge on drafts; no-access state.
  - [ ] Tests: Property 14 (DB); existing recurring tests green; web tests; screenshots.

## Stream 3: reports

- [ ] S11. Report basis (8.1, 8.2) — owner may veto (decision 14)
  - [ ] Canonical-lane bounds on `accounting_date`; functional amounts for activity and `canonical::balance_expr`; legacy lane unchanged.
  - [ ] Basis note on the reports screen; behaviour change called out in the pull request.
  - [ ] Tests: Property 15 (DB); `finance_sme_reports.rs`, golden parity and `perf_bench.rs` green.

- [ ] S12. Cash-flow statement (9.1 to 9.4)
  - [ ] Migration `cash_flow_classes`; schema_diff list.
  - [ ] `reporting.cash_flow.classify` (`period:close`, reach `Always`); pure fold; reads `reporting/cash_flow`, `reporting/list_cash_classes` (binding entity, its primary book; never `canonical::scope`).
  - [ ] Web: cash-flow report kind; Cash classes dialog; default-class list under the statement.
  - [ ] Tests: Property 16, Property 17 (unit); two-entity DB example; web tests; screenshots.

- [ ] S13. Report export (10.1 to 10.4)
  - [ ] Server `ReportTable` builders, CSV writer (BOM plus `tableToCsv` format), `ledger/report-pdf` v1, export route with the 10,000-row cap.
  - [ ] Shared fixtures in `apps/core/tests/fixtures/report_tables/` used by Rust and vitest (one leading BOM stripped).
  - [ ] Web export menu (CSV, PDF) replacing on-screen CSV; print kept.
  - [ ] Tests: Property 18, Property 22 (unit); fixture agreement; size cap and capability refusal.

- [ ] S14. GL budgets backend (11.1 to 11.4)
  - [ ] Migration `gl_budgets` (four tables); schema_diff list.
  - [ ] Commands `reporting.budget.create | revise | set_status` (`period:close`, reach `Always`).
  - [ ] Reads `list_budgets`, `get_budget`, `budget_vs_actual` (budget's own entity and book), `budget_prefill`, `preview_budget`, `preview_budget_import`.
  - [ ] Tests: Property 19 (unit); Property 21 (DB); idempotent replay; income-statement accounts only; tenant and entity isolation.

- [ ] S15. Budgets UI and budget-vs-actual (screens for 11.1 to 11.4)
  - [ ] Budgets list, grid editor with server totals, prefill, CSV import with preview, status changes, revision history.
  - [ ] Budget-vs-actual report kind with export.
  - [ ] Tests: every state; table model tests; screenshots (grid scrolls inside its region at 375px).

## Closing

- [ ] S16. Mobile parity (13.1, 13.2) — optional; may move to Phase 3.
  - [ ] Send and share PDF on invoice detail; cash flow and budget-vs-actual on reports.
  - [ ] Tests: jest; `npx expo export --platform android`.

- [ ] S17. End-to-end verification and documentation
  - [ ] Browser scenario from `design.md` S17 against a local stack with Mailpit.
  - [ ] Endpoint documentation under `docs/finance-os/contracts/v1/`; roadmap Phase 7 progress lines; `AGENTS.md` env list.
  - [ ] Property 20 (reach coverage over every command this spec added, including the internal dunning run) green.

## Progress log

- 2026-12-25: Spec refreshed. S1 and S2 described SMTP; the mail gateway replaced it, so S1 shrank to pinning the message and S2 is not needed. Links replace attachments. ADR-0019 sets two decimals. The 19 decisions are listed in `design.md`.
- 2026-12-25: S1, S3, S4, S4b, S5, S6, S7 and S10 backends and the typed client (`packages/api-client/src/documents-out.ts`) written. The owner moved Rust compiling to CI part-way, so **no Rust in these slices has been compiled, linted or tested**, and no PDF has been looked at; their boxes stay open until CI passes. The client type-checks, lints and passes its 9 tests.
- 2026-12-25: PDF crate: `lopdf` 0.42.0 writes the file and `ttf-parser` 0.25.1 measures and subsets the font. Both were already in the lock file under `pdf-extract`, are MIT or MIT/Apache-2.0, and need no new download. `png` 0.18.1 (logos) and `hmac` 0.12.1 (links) were there too. The typeface is Inter 4.001 (OFL 1.1), as in the web app.
- 2026-12-25: Found and fixed in S10: the worker's daily recurring scan asked for `policy:manage`, which its `DATA_ENTRY` membership never has, so no recurring invoice was drafted on its own. `projects.recurring.create` ignores the lines it is sent; the client adds them as the first version.
- 2026-12-25: S12, S13, S14 and the server side of S15 written, with `reports.ts` and `budgets.ts` in the client. **No Rust in them has been compiled, linted or tested**; their boxes stay open until CI passes. Every migration, guard and statement was run on Postgres 16 with psql, and the client type-checks, lints and passes its tests. Screens are the web session's.
- 2026-12-25: a fiscal year's and period's `end_date` is the first day after it. Budgets go by `start_date <= day < end_date`, and show people the last day.
- 2026-12-25: S13 differs from the design in two ways. The PDF template is `documents_out/pdf/report.rs`, beside the code it reuses. Fixtures are written by the web's own `model.ts` and `csv.ts`; the cash-flow and budget tables, which the web does not have yet, are defined once in the client (`cashFlowTable`, `budgetTable`) and held to the same fixtures.
- 2026-12-25: S14 keeps budgets to the 100 accounts of decision 13. A budget's id is its create command's, so a retry names the same budget. Names are unique within a fiscal year. Activating and retiring take the revision the person saw.
- 2026-12-26: The owner accepted decision 14, so S11 is in: the profit and loss, balance sheet, trial balance and account balances go by accounting date and functional amounts on the canonical lane. The web and mobile report screens now say so. S11's boxes stay open until its tests pass on CI.
