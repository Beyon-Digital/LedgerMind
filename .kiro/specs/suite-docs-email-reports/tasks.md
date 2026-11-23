# Outbound email, sales documents and reports: tasks

Order: spec, then seventeen slices, each its own branch off `main` and its own pull request, merged in the order below. Local gate before every push: from `apps/core`, `CARGO_INCREMENTAL=0 cargo test`, both `cargo clippy … -- -D warnings` runs, `scripts/run-suite-counted.py` where Docker is available (record when it is not), DB cases on a private Postgres through `LEDGERMIND_TEST_PG_HOST`; for web and mobile, lint at zero warnings, tsc, prettier, tests, the spec token check (`rg -n '#[0-9a-fA-F]{3,8}\b|-\[(#|\d)[^\]]*\]' src --glob '!*.css'` returns nothing) and screenshots at 375px and 1280px in light and dark. Tick a box only with its proof. Every slice that adds a command also adds its authority row (sorted), its reach row (sorted) and regenerates `reach/catalog.txt`; every slice that adds a table appends it to `tests-container/tests/schema_diff.rs`. Every slice whose code touches a new table from an existing shared path follows "Schema presence on shared paths" in `design.md` and adds the absent-table test for that call site. Owner decisions are listed in `design.md`; the defaults below are what gets built unless the owner says otherwise.

- [ ] 0. Spec (requirements, design, tasks) reviewed by the owner, including the 19 default decisions and the review resolutions.

## Stream 1: outbound email

- [ ] S1. Mail transport and fail-closed gate (1.1 to 1.6, 1.9)
  - [ ] `apps/core/src/mail/config.rs`: `MailSettings`, `MailReadiness`, pure `readiness_from`, plaintext only to loopback, `localhost` or a credential-less single-label host, password redaction, `SMTP_PASSWORD_FILE`.
  - [ ] `mail/gate.rs`: process-scoped `install` and `gate()` (uninstalled is `NOT_CONFIGURED`); installed by `main.rs`, `bin/core_worker.rs` and the local runtime.
  - [ ] `mail/compose.rs`: header safety, RFC 2047 display names, deterministic `Message-ID`, multipart text, HTML and attachments.
  - [ ] `mail/smtp.rs`: `SmtpSender` over `lettre` (exact pin, rustls, verified certificates), pure `classify`.
  - [ ] `OutboundMessage` new fields; `DeliveryAdapter::{dedupes_by_key, customer_facing}`; `RecordedSink` records the new fields.
  - [ ] Gate check in `document_delivery::service::{dispatch, requeue}` before and inside `uow::execute` (no change to the generated `api/v2/domains/integrations.rs`).
  - [ ] `api/v2/meta.rs::availability` takes the gate for `mail::SEND_OPERATIONS`; extend its proptest.
  - [ ] `finance_delivery.rs` fixture installs `MailGate::recording_for_tests()`.
  - [ ] Optional `mailpit` service under a `mail` profile in `docker-compose.yml`; env list in `AGENTS.md`.
  - [ ] Tests: Property 1, Property 3, Property 4 (unit proptests); Property 2 in its own binary `apps/core/tests/mail_fail_closed_db.rs`; `finance_delivery.rs` green.

- [ ] S2. At-most-once and the delivery lane, test-bound only (1.6, 1.7)
  - [ ] Migration `delivery_send_markers` (new file; `PRIMARY KEY (job_id, attempt_no)`; append-only trigger); schema_diff list.
  - [ ] Per-attempt marker in `worker::prepare` when the adapter does not dedupe by key: park only when a marker for this `(job_id, attempt_no)` has no `delivery_attempts` row; schema probe fails closed (`schema_not_ready`).
  - [ ] `document_delivery.resend_after_unknown` (suite command, `invoice:issue`, reach `Always`); `requeue` refuses `send_outcome_unknown`.
  - [ ] `DocumentDeliveryLane`; `HostExtras` and `standard_host_with` (`standard_host` and `standard_host_with_media` delegate unchanged); no production adapter passed yet.
  - [ ] Tests: Property 5 (including 4xx-then-success); `tests-container/tests/finance_outbound_email.rs` through a Mailpit container pinned by digest with the lane injected; tenant isolation; denied capability; absent-table test.

- [ ] S3. Sender profile and presentation facts (2.1 to 2.3)
  - [ ] Migration `document_presentation` (`sender_profile_revisions`, `commercial_document_presentation` with `missing`, `original_header_id` index if absent); schema_diff list.
  - [ ] `commercial/documents/presentation.rs`: `build_facts` (never fails on missing data), `capture_at_issue` (called in `issue_document` behind the schema probe), capture-after-issue.
  - [ ] Commands `commercial.sender_profile.save` (`entity:manage`, reach `Exclude`) and `commercial.document.capture_presentation` (`invoice:issue`, reach `Always`).
  - [ ] Reads `commercial/get_sender_profile`, `commercial/get_presentation_facts`, `commercial/preview_presentation_gaps`.
  - [ ] Tests: Property 6 (DB); absent-table test; issue snapshot digests unchanged (documents container suites and `finance_document_math.rs` green).

- [ ] S4. PDF, email content and production binding (1.8, 1.10a, 2.4 to 2.6, 2.8, 2.11)
  - [ ] Spike: choose the PDF crate (`krilla` or `pdf-writer` + `subsetter`) by Property 7; record the choice and pin in the Progress Log.
  - [ ] `apps/core/src/pdf/{model,font,writer,document}.rs`; vendored Noto Sans with `OFL.txt`.
  - [ ] `mail/templates.rs`: `ledger/document-email` v1 with typed context and escaping.
  - [ ] Migration `delivery_pdf_and_parts` (`delivery_pdf_artifacts` entity-scoped with `evidence_id`, `delivery_message_parts`); schema_diff list.
  - [ ] Dispatch and requeue pin the cover and the PDF (evidence recorded as `ensure_artifact` does); prepare builds multipart messages; a customer-facing adapter parks unpinned intents (`content_not_pinned`); v1 body only through `RecordedSink`.
  - [ ] `core_worker` and the local runtime pass `SmtpSender` to `standard_host_with` when the gate is ready; heartbeat reason when not bound.
  - [ ] `wire::read_bytes`; `GET reads/commercial/document_pdf`; `requestBytes` in `packages/api-client`.
  - [ ] Tests: Property 7, Property 8, Property 23 (unit proptests); pinned bytes and evidence on retry (DB); backlog intent parked then requeued with parts (DB); parts-absent branch; Mailpit attachment hash (container).
  - [ ] Release note: first SMTP deploy parks any backlog for a decision.

- [ ] S5. Send, download and history on screen (2.2 warning, 2.7, 2.9, 2.10)
  - [ ] Read `integrations/list_document_deliveries` (needs-decision and not-sent reasons).
  - [ ] `features/sales/`: `SendDocumentDialog`, `DeliveryHistory`, `DownloadPdfButton` (capture then retry), `EmailNotConfiguredNotice`, `MissingFactsNotice`.
  - [ ] Settings: sender profile section.
  - [ ] Invoice detail, issue step and issued page wired; replace the "Issuing does not email the customer" copy with configuration-true text.
  - [ ] Tests: every state including not configured, needs a decision and not sent; the resend acknowledgement; DB test for the read; screenshots.

- [ ] S6. Email preferences, manual reminders and send-time checks (1.10b-c, 3.1 to 3.5)
  - [ ] Migration `email_preferences_and_notices` (`party_email_preferences`, `party_email_blocked` with the survivor opt-in rule, `dunning_notices` with `intent_id` index); schema_diff list.
  - [ ] `commercial.party.email_preference.set` (`party:write`, reach `Exclude`, records on `resolve_party`).
  - [ ] Opt-out refusal in dispatch, requeue and `resend_after_unknown`; cancel in `worker::prepare` for opt-out and for reminders no longer due (`rows::mark_cancelled`, job completed, no work item); schema probes.
  - [ ] `receivables.reminder.send` (`invoice:issue`, reach `Always`): server-derived local date, header-first locking, `ledger/reminder-email` v1 with escaping, PDF attached or omitted per 2.6, pinned open amount.
  - [ ] `act_gate::excluded_reason` prefixes (owner decision 15); reach coverage stays green.
  - [ ] Reads `commercial/get_email_preferences` (with inherited source), `receivables/list_dunning_notices`.
  - [ ] Web: party record Email section (inherited block, opt-in on survivor); Send reminder dialog on the invoice.
  - [ ] Tests: Property 9, Property 24 (DB); reminder dedupe per local date and refusals; absent-table tests; reminder and void on two connections do not deadlock; web tests; screenshots.

- [ ] S7. Dunning schedule (4.1 to 4.7)
  - [ ] Migration `dunning_policies` (`dunning_policy_revisions`, `dunning_policy_activations`); schema_diff list.
  - [ ] Commands `receivables.dunning.policy.save | activate | deactivate` (`entity:manage`, reach `Exclude`).
  - [ ] Pure `receivables::dunning::select`.
  - [ ] Internal `receivables.dunning.run` (worker principal only, not mounted, `suite::INTERNAL` in the capability report, reach `NotForModel`, in `excluded_reason`): pages keyed `worker:dunning:<entity>:<date>:<page>`, notices as cursor, header-first locking, savepoint per item with `SKIPPED send_failed:<reason>`.
  - [ ] `ReceivablesDunning` lane (bound only when mail is ready and a delivery adapter is bound; after the send hour in the entity timezone; pages until none eligible).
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
