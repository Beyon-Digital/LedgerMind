# Outbound email, sales documents and reports: design

Builds on the document delivery lane (`apps/core/src/finance/integrations/document_delivery/`), the commercial documents lane (`finance/commercial/documents/`), receivables (`finance/receivables/`), recurring templates (`finance/projects/recurring.rs`), the accounting report service (`apps/core/src/accounting/`), the hand-written v2 surface (`api/v2/suite/`), and the web features `money-in` and `reports`. All new schema is forward-only tenant-template migrations; nothing posted, issued or recorded is ever edited.

## Refresh of 25 December 2026 (read this first)

The design below was written for an SMTP relay. PR #170 replaced that with an HTTP mail gateway before any of it was built. Where the text below says SMTP, `lettre`, `mail/`, send markers, `resend_after_unknown`, attachment or Noto Sans, this section wins.

**What exists.** `mail_gateway::Gateway` implements `DeliveryAdapter`; `DeliveryPass` (`core-worker`) drains `document_delivery.deliver` jobs for every served tenant when a gateway is set and leaves them queued when it is not. The gateway dedupes on `key`, which is the exactly-once contract `adapter.rs` always asked for, so S1's transport and S2's per-attempt send markers are not needed. `RecordedSink` still stands in for it in tests.

**What was missing.** Nothing calls `document_delivery.dispatch`. A dispatched intent would send the internal HTML artifact, which shows the customer's UUID and an internal footer. The gateway takes no attachment, so there was no way to give a customer the document.

**What is built** (`finance/documents_out/`):

| Part | Where | Notes |
|---|---|---|
| Sender profile | `profile.rs`, `sender_profile_revisions`, `sender_logos` | The logo is stored by content hash, so a frozen document keeps the logo it was issued with. |
| Presentation facts | `presentation.rs`, `commercial_document_presentation` | Captured in `issue_document` behind the schema probe, else on first use. |
| Printed amounts | `printed.rs`, `render::format_money_printed` | ADR-0019. One module feeds the PDF, the customer page and the email. |
| PDF | `pdf/` over `lopdf` and `ttf-parser` | Both were already in the lock file through `pdf-extract`. Inter (OFL, the web app's typeface) is embedded and subset to the glyphs used. |
| Statement snapshot | `statement.rs`, `customer_statements` | Built from `sme.statement`, frozen by `receivables.statement.prepare`. |
| Links | `links.rs`, `document_links`, `document_link_views`, `api/v2/public_documents.rs` | See below. |
| Message | `message.rs`, `delivery_messages` | Subject and escaped HTML with a link placeholder. |
| Reminders | `reminders.rs`, `dunning.rs` | Slices S6 and S7. |

**Link tokens.** `token = base64url(tenant_id || link_id || HMAC-SHA256(DOCUMENT_LINK_SECRET, "document-link/v1" || tenant_id || link_id))`. The tenant id routes the request with no global table, so there is no cross-database write (ADR-0007). A forged token fails before any database work. Because the token can be computed again from the link's id, the pinned email body stores a placeholder and the worker fills it in: no table, receipt or audit row ever holds a working link, and every retry sends the same bytes. The stored SHA-256 is compared as well, so changing the secret, or a row, ends the link.

**The worker's authority.** The production worker is enrolled as `DATA_ENTRY`, so the schedule cannot hold `invoice:issue`. `receivables.dunning.run` asks for `invoice:draft` and is refused on every channel but the worker's; what authorises the email is the person with `entity:manage` who turned the policy on. For the same reason `projects.recurring.scan`, which asked the worker for `policy:manage`, was always refused; S10 fixes it.

**Public routes are not commands.** Views and a customer's unsubscribe have no signed-in principal, so they do not pass `uow::execute`. Each writes one append-only row in the tenant's own schema, found through the signed token, and nothing else.

### What became of the 19 default decisions

| # | Decision | Now |
|---|---|---|
| 1 | SMTP relay | **Changed**: the mail gateway. Sending fails closed when it is unset. |
| 2 | Sender identity | **Changed**: the gateway owns the address. The business name and reply address are in the body. |
| 3 | Crash during a send | **Changed**: retried under the same key; the gateway dedupes. No send markers, no acknowledgement step. |
| 4 | Opt-out by staff only | **Changed**: also by the customer, from the signed link, for reminders only. |
| 5 | Reminders off by default | **Kept**, with the same suggested ladder. |
| 6 | Four decimals on customer documents | **Changed** by the owner: two (ADR-0019). |
| 7 | PDF | **Kept** as server-side pure Rust; `lopdf` and Inter instead of `krilla` and Noto Sans. Unsupported scripts refuse the PDF, not the send. |
| 8 | Facts beside the snapshot | **Kept**. |
| 9 | Sender profile rather than the entity profile | **Kept**, with tax id, logo, bank details and UPI id added. |
| 10 | Quote validity reuses the due date | **Kept**. |
| 11 | Recurring drafts only | **Kept**. |
| 12 | Numbering defaults | **Kept**, not built here. |
| 13, 14 | Budget size, report basis | **Kept**, not built here. |
| 15 | Gate exclusions | **Kept**: dunning policy, dunning run, sender profile and email preferences are excluded outright. |
| 16 | Capabilities | **Kept**: links and statements use `invoice:issue`. |
| 17, 18 | Exports, mobile | **Kept**, not built here. |
| 19 | Backlog on first deploy | **Kept**: an intent with no pinned message is parked, never sent; requeue pins one. |

**AI default for sending.** Sending a document, creating a link and sending a reminder are `Always` in the reach table: no policy preset, including one that allows other writes, lets an AI do them without a person. On a new workspace ("Review everything") nothing differs from any other write. The scheduled dunning run is not an AI write; its human decision is turning the policy on.

## Review resolutions

Adversarial review raised 28 objections (two pairs were duplicates). Each was checked against the working tree; the fixes are folded into the requirements, the sections below and `tasks.md`.

| # | Objection | Verdict | Resolution |
|---|---|---|---|
| 1, 14 | Marker keyed `(intent_id, enqueue_seq)` parks every retryable failure as `send_outcome_unknown`. | Real. `finalize_failed` records `FAILED_RETRYABLE` and leaves the intent `QUEUED` (`worker.rs:268-345`); only `mark_requeued` bumps `enqueue_seq` (`rows.rs:449-475`). | Marker is now per attempt: primary key `(job_id, attempt_no)`, the same identity as `delivery_attempts` (`UNIQUE (job_id, attempt_no)`, `m20261002_000129…sql:242`). `queue::fail` is the only place `jobs.attempts` grows (`jobs/queue.rs:334-387`), so a retry gets a new `attempt_no` and no marker, while a crash re-lease keeps the same `attempt_no` and finds a marker with no attempt row. Prepare parks only then. Property 5 now includes 4xx-then-success schedules; requirement 1.6 says a retryable failure never becomes unknown. |
| 2 | Default `PER_FISCAL_YEAR` series cannot work, and the 16-character rule misstated the number format. | Real. The key is `period.fiscal_year_id.to_string()` (`issue.rs:199`, 36 characters) written to `VARCHAR(15)` columns (`m20261002_000125…sql:291, 321`); the bookless fallback `FY<year>` (`issue.rs:203`) fits but the number is prefix plus sequence (`rows.rs:791`) under `UNIQUE (entity_id, document_number)` (`000125…sql:386-388`), so year two collides. | Default series is now `CONTINUOUS` (owner decision 12). S8 adds a guard: `commercial.document_series.upsert` and the issue path refuse `PER_FISCAL_YEAR` with `numbering_scope_unsupported` instead of a storage error or a collision. The 16-character warning is computed as prefix length plus seven digits. Year-in-number numbering is deferred with its reason. |
| 3 | S3 and S4 make existing paths write to new tables that module-DDL container suites never create. | Real. `finance_documents.rs:106-127` and `finance_delivery.rs:157-180` apply `documents::ddl::TENANT_DDL` (an `include_str!` of the module SQL, `documents/ddl.rs:9`) and the delivery module DDL; about thirty container suites apply the documents DDL; `hsn_sac` exists only in `m20261119_000161…sql:7`. | New section "Schema presence on shared paths": every new read or write on an existing path probes its table with `to_regclass` first (precedent `documents/rows.rs:1065`). Absence either skips an optional enrichment (capture at issue, pinning parts, opt-out lookup, where absence proves there is nothing to honour) or fails closed (send marker). The suites stay green by that rule, and each slice's DB tests run on the full tenant template. |
| 4 | Quote valid-until in `due_date` leaks into the converted invoice. | Real. `conversions.rs:107` copies `due_date`; `resolve_terms` returns an explicit due date and skips terms (`issue.rs:644-650`); the open item freezes it (`000127…sql:94-96`). | S8 changes the conversion draft to `due_date: None`, so terms decide at issue (or a person sets a date on the draft). Requirement 5.5 states it; a DB test proves terms and early discount apply after conversion. |
| 5, 16 | S2 binds a live SMTP lane before pinned content exists; the backlog and every pre-S4 dispatch would go out with the v1 body (party UUID, internal footer). | Real. `render.rs:147, 212-213, 227`; dispatch is public today. | Production binding moves from S2 to S4. S2 builds the lane and markers but only tests inject an adapter. In S4 a customer-facing adapter refuses any intent without pinned parts (`content_not_pinned`, parked for a person), so the backlog is parked, never sent; a person's requeue pins fresh parts and re-checks opt-out. The v1 fallback stays only for the in-process `RecordedSink`. |
| 6 | One unrenderable PDF in a 100-item dunning page fails the whole page daily. | Real. | Reminders attach the PDF only when it renders; `unsupported_glyphs` sends without the attachment and records `attachment_omitted` (requirement 2.6). Each item runs inside a savepoint (`DatabaseTransaction::begin` nests); a domain refusal rolls back that item alone and records `SKIPPED send_failed:<reason>` with a work item (requirement 4.4). Pure checks (glyph coverage, header safety, address syntax) run before any write. |
| 7 | Readiness from the process environment has no seam; existing delivery tests would turn into `FEATURE_UNAVAILABLE`. | Real. `finance_delivery.rs:628, 1292, 1304, 1544` call the services with no SMTP variables. | The gate is installed once per process (`mail::install`) by `main.rs`, `core_worker` and the local runtime; uninstalled means `NOT_CONFIGURED`. Each Rust test file is its own process: `finance_delivery.rs` installs a recording-ready gate in its fixture; Property 2 runs in its own test binary that installs nothing. No signature change reaches the generated `api/v2/domains/integrations.rs:19-60`. |
| 8, 18 | Dunning run identity, paging and authority contradict 4.6; any capability holder could call it; Property 20 says every send op is `Always`. | Real. `projects.recurring.scan` is mounted with `policy:manage` (`authority.rs:765`, route in `ops.rs`). | 4.6 rewritten for pages keyed `worker:dunning:<entity>:<date>:<page>`; the notices are the cursor, so replays cannot shift page boundaries. The run is internal: not mounted, refused for any principal but the worker principal, listed in a new `suite::INTERNAL` chained into the capabilities report (as `ops::INTERNAL` is, `meta.rs:95-105`), `NotForModel`, and caught by `act_gate::excluded_reason`. Property 20 now says person-initiated sends are `Always`. |
| 9 | `receivables.reminder.send` locks open item then header, opposite to void and issue. | Real. Dispatch takes `get_header_for_update` (`intents.rs:196-198`); void locks the header then calls `on_document_voided` (`corrections.rs:134`); the global order is business aggregates by stable id (`contracts/v1/lock-order-and-transactions.md:5-13`). | Reminder and the dunning run read the open item unlocked to find its header, lock the header `FOR UPDATE` first, then the open item `FOR SHARE`, then re-verify; the run processes items sorted by header id. |
| 10 | A queued or retrying reminder can go out after payment or dispute. | Real. `prepare` checks only intent state and `header.status` (`worker.rs:104-123`). | Requirement 1.10: prepare re-checks a reminder (identified by its `dunning_notices.intent_id`) and cancels it (`QUEUED → CANCELLED`, a legal transition, `000129…sql:74`; the state is reserved for this kind of use, `types.rs:79`) with no work item. Property 24. |
| 11 | `standard_host_with_delivery` drops the media and data-dir parameters the local runtime needs. | Real. `local/embedded.rs:966` uses `standard_host_with_media`; `compose.rs:385-405`. | Replaced by `standard_host_with(registry, cfg, disabled, HostExtras { media, data_dir, delivery })`; `standard_host` and `standard_host_with_media` keep their signatures and delegate. |
| 12 | Emailed PDFs stored without an evidence object. | Real. `delivery_render_artifacts.evidence_id … NOT NULL` (`000129…sql:144`). | `delivery_pdf_artifacts` gains `evidence_id NOT NULL REFERENCES evidence_objects`, recorded through `evidence::objects::record` (`evidence/objects.rs:127`) exactly as `intents::ensure_artifact` does (`intents.rs:104`). |
| 13 | S11 changes bounds and activity to functional amounts but `current_balance` stays transaction currency. | Real. `canonical::balance_expr` sums `debit_amount - credit_amount` (`canonical.rs:90-98`), used at `service.rs:127` and `:499`. | S11 also switches `balance_expr` to `functional_debit - functional_credit`; requirement 8.1 names the column; Property 15 covers it. |
| 15 | Opt-out is checked only at dispatch, not at send, requeue or resend. | Real. `prepare` (`worker.rs:88-187`) and `requeue` (`service.rs:171-201`) do not consult it. | Checked in dispatch, requeue, `resend_after_unknown` (refuse) and `worker::prepare` (cancel). Requirements 1.10, 3.2; Property 24. |
| 17 | Duplicate of 5. | Real. | See 5. |
| 19 | Manual reminder takes a client `as_of`, defeating per-day dedupe. | Real. | No `as_of` input: the server derives the local date from `legal_entity_profile.accounting_timezone` (`finance/context/entity.rs:31`). |
| 20 | Property 18 byte equality conflicts with the BOM. | Real. `tableToCsv` has no BOM; `downloadCsv` adds it (`csv.ts:24-28, 54-58`). | Server CSV is BOM plus `tableToCsv` output; the fixture comparison strips exactly one leading BOM. Requirement 10.1 states it. |
| 21 | Opt-out glossary and Property 9 disagree; an opt-out inherited through a merge cannot be reversed. | Real. | One rule: an opt-out on any member blocks the family until an opt-in for that scope is recorded on the survivor after it; new events always land on `resolve_party(party)`. Glossary, 3.1, 3.3 and Property 9 aligned; the party record shows the inherited source. |
| 22 | `delivery_pdf_artifacts` not entity-scoped. | Real. Sibling is `UNIQUE (entity_id, …)` (`000129…sql:150`). | Unique key `(entity_id, template, version, locale, content_hash)`; trigger forbids changing `entity_id`. |
| 23 | Several properties map to more than one test. | Real. | Each property now names one canonical proptest. Splits: report PDF determinism is Property 22; budget revision history is Property 21; the TypeScript `quote_status` and web CSV agreement are fixture tests, not properties. |
| 24 | No escaping requirement for customer-facing HTML. | Real. The v1 renderer escapes (`render.rs:53-55`), nothing binds new templates. | Requirement 2.11 and Property 23. |
| 25 | Budget-vs-actual and cash flow inherit `canonical::scope`, which picks the first entity. | Real. `canonical.rs:67-85`. | New reads resolve entity from the binding and use the budget's own `book_id` (or the binding entity's primary book for cash flow). Existing statements' entity selection is a pre-existing limitation, listed as deferred. |
| 26 | `CORE_DEV_AUTH=1` permits plaintext SMTP to any host. | Real. In the API process the flag matters only without canonical auth (`main.rs:98`); the mail rule would apply regardless. | Dropped. Plaintext only to loopback or `localhost`, or to a single-label container host with no credentials. Requirement 1.4 and Property 1. |
| 27 | Undefined behaviour when presentation inputs are missing at issue. | Real. | Capture never blocks issue; missing fields are recorded by name; the PDF says "not on file"; the issue screen warns beforehand; correction is forward only (requirement 2.2). |
| 28 | "Sending anything to an outside party always needs a person" contradicts automated dunning. | Real (wording). | The constraint now names policy activation by a person as the human decision and states why no AI origin can reach the run (internal, unmounted, `NotForModel`, excluded by the gate). |

## Findings that shaped the design

Every claim below was checked in the working tree on branch `feat/ai-operator-remaining` (19 November 2026).

**Email**

- The delivery lane is complete but has no real sender. `DeliveryAdapter` (`document_delivery/adapter.rs:28-37`) is the seam; the only implementation is the in-process fake `RecordedSink` (`adapter.rs:73-156`), and the module states it never makes "a real SMTP call" (`document_delivery/mod.rs:17-18`). `apps/core/Cargo.toml` has no SMTP crate and no PDF crate.
- Nothing drains delivery jobs in production. `document_delivery.dispatch` enqueues a `document_delivery.deliver` job (`intents.rs:306-327`), but `standard_jobs_with_media_and_host` registers only enterprise, revenue, recurring and extraction handlers (`finance/jobs/compose.rs:296-366`) and `compose_host` binds five lanes, none for delivery (`compose.rs:407-430`). `worker::deliver_once` (`document_delivery/worker.rs:375`) and its self-claim `rows::claim_delivery_jobs` (`rows.rs:595`, which takes every due `QUEUED` delivery job) are called only from `tests-container/tests/finance_delivery.rs`. Today a dispatched email stays `QUEUED` forever, and dispatch is publicly callable, so a backlog may exist.
- The adapter contract demands provider-side dedupe on `provider_message_key` (`adapter.rs:11-15, 30-32`). SMTP has no idempotency key, so a real SMTP sender cannot meet that contract by itself; the worker must stop a blind resend (requirement 1.7).
- Job attempts grow only in `queue::fail` (`jobs/queue.rs:334-387`); a lease that expires after a crash is re-claimed with the same `attempts` (`rows.rs:640-644` only bumps `fencing`). The worker's attempt number is `job.attempts + 1` (`worker.rs:185`), and `delivery_attempts` is unique on `(job_id, attempt_no)` (`m20261002_000129…sql:242`). A retryable failure keeps the intent `QUEUED` in the same generation (`worker.rs:268-345`); only a requeue bumps `enqueue_seq` (`rows.rs:449-475`).
- The rendered body is canonical HTML (`types.rs:16-21`, `render.rs:132`) and is sent as the message body. It shows the party as its UUID (`render.rs:147, 227`) and an internal footer (`render.rs:212-213`): the issue snapshot (`commercial/documents/issue.rs:141-170`) freezes `party_id` but no names, addresses or tax identities, and `legal_entity_profile` (`m20261002_000114_create_finance_context_tables.sql:10-25`) has a legal name but no address. A customer-facing document needs facts the snapshot does not hold, and the snapshot is digest-verified (`intents.rs:171-185`), so the facts go beside it, never into it.
- The dispatch dedupe key is (document, snapshot digest, channel, purpose, locale) (`intents.rs:240-246`, `digest.rs:56`); a replay with a different explicit recipient is an idempotency conflict (`intents.rs:283-302`). "Send again" and "send to a different address" therefore need a new purpose. Purpose is not stored on the intent (`types.rs:233-235` is on the spec), so a reminder is recognised by its `dunning_notices.intent_id`.
- Dispatch locks the header first (`intents.rs:196-198`); void locks the header then touches open items (`corrections.rs:134`). The global lock order puts business aggregates in stable-id order (`docs/finance-os/contracts/v1/lock-order-and-transactions.md:5-13`).
- Dispatch is gated on `invoice:issue` or `bill:post` (`service.rs:103-106`, authority `finance/commands/authority.rs:314-315`). The AI reach table already marks `document_delivery.dispatch` and `.requeue` `Always` (`finance/copilot/reach/decisions.rs:114-115`). The HTTP handlers that call `service::dispatch` and `service::requeue` are generator output (`api/v2/domains/integrations.rs:19-60`), so the readiness seam must not change those signatures.
- The capability report already has a pure, property-tested availability rule with a configuration reason for the vault (`api/v2/meta.rs:29-48`, test at `meta.rs:480-555`) and already lists internal worker operations (`meta.rs:95-105`); mail readiness follows that pattern. The vault's readiness (`finance/vault.rs:116-129`) is the template for `MailReadiness`.
- Rendered artifacts are entity-scoped and evidence-backed (`m20261002_000129…sql:130-150`, evidence recorded in `intents.rs:104`).
- AR open items carry lifecycle, dispute state, promised date and the exact `open_amount` (`receivables/types.rs:233-267`, lifecycle `types.rs:27-32`, dispute `types.rs:57-61`), which is everything a reminder rule needs. Party email addresses are `party_contact_channels` rows resolved by `recipients::resolve` (`recipients.rs:37`). Merged parties resolve through `resolve_party` and `party_family` (`m20261119_000160…sql:48-70`).
- The worker already runs per-entity daily sweeps with a day-scoped idempotency key (`RecurringScan`, `compose.rs:163-200`, key at `compose.rs:184`); the dunning lane copies the shape. The local runtime composes its worker through `standard_host_with_media` (`local/embedded.rs:966`; `compose.rs:395-405`), the hosted worker through `standard_host` (`bin/core_worker.rs:56`).

**Sales documents**

- Quotes, credit notes and debit notes are kinds of the same document (`commercial/documents/types.rs:37-102`); quotes never post (`types.rs:78-82`). Quote conversion exists and is idempotent per quote (`receivables/conversions.rs:34-135`); it copies the quote's due date into the invoice draft (`conversions.rs:107`), and an explicit due date bypasses payment terms and their early discount (`issue.rs:644-650`). Credit notes are issued by `commercial.document.correct` with optional explicit lines (`CorrectSpec`, `types.rs:622-655`), materialize a credit settlement source at issue (`receivables/issue_hook.rs:33-49`), and are applied with `corrections.credit.apply` (`settlements/corrections/types.rs:47-54`).
- Nothing caps cumulative credit: `create_correction_draft` (`commercial/documents/corrections.rs:152-278`) checks kind, party, book, currency and the independent reason but not how much of the original has already been credited. Two partial credit notes can exceed the invoice.
- No numbering series is created anywhere: `resolve_active_series` fails with `no_active_series:<kind>` (`documents/rows.rs:103-129`), only `commercial.document_series.upsert` (`documents/service.rs:182-183`) writes series, and no web screen calls it. `PER_FISCAL_YEAR` is broken as noted in review resolution 2 and has no test.
- The web app has full-amount credit only (`apps/web/src/features/money-in/InvoiceChangeDialog.tsx:44-48`), browser print (`PrintInvoiceButton.tsx:1-12`) and the honest "Issuing does not email the customer" copy (`InvoiceIssuedPage.tsx:164`). No quote, credit-note or recurring screen exists (`apps/web/src/app/routes.tsx:90-180`).
- Recurring templates live in projects and work without a project (`TemplateCreateSpec.project_id: Option`, `projects/types.rs:1591-1608`). Generation creates a draft or an approval intent, never an issue (`recurring.rs:880-970`, modes `types.rs:596-615`). Template lines lose their tax code, item, account and discount when drafted (`recurring.rs:1059-1063, 1090-1094`). There is no list read for templates or occurrences (only `get_template`, `get_occurrence`, `ops.rs:3503-3528`). `projects.recurring.create` requires `policy:manage` (`authority.rs:748-749`).

**Reports**

- The statements read the canonical book through `accounting::service` (`accounting/service.rs:554-690`), bound periods on `posted_at` (`service.rs:440-462`), not on `book_journal_lines.accounting_date` (`m20261002_000117_create_posting_tables.sql:57-80`), and sum transaction-currency `debit_amount` both for activity and for the `current_balance` column (`canonical.rs:90-98`, used at `service.rs:127, 499`). The lane and book come from `canonical::scope`, which takes the first entity in the schema (`canonical.rs:67-85`).
- `chart_of_accounts` has only five account types and no subtype (`m20260824_000101…rs:40-47`, `accounting/types.rs:11-63`); financial meaning attaches only through explicit mappings (`master_data/account_roles.rs:1-3`). Cash accounts are identifiable through `bank_accounts.ledger_account_id` (`m20261002_000124_create_banking_tables.sql:196-222`); fixed-asset cost and accumulated depreciation accounts through `fa_assets.asset_account` and `acc_dep_account` (`m20261004_000147_create_finance_assets.sql:50-52`).
- Budgets exist only as spend envelopes in procurement and projects (`proc_budgets`, `m20261003_000136…sql:38`; `proj_budgets`, `m20261003_000141…sql:121`); there is no GL budget. Fiscal periods are rows per book (`fiscal_periods`, `m20261002_000114…sql:83-101`).
- Report CSV is built in the browser from the rows on screen (`apps/web/src/features/reports/csv.ts`), so paged reports (aging, statements, 200 rows a page, `reports/api.ts:22`) export only what was loaded. `tableToCsv` emits no BOM; the download adds one (`csv.ts:24-28, 54-58`). The web never sums money ("money as text end to end (never parsed, never summed here)", `money-in/invoice-changes.ts:5-6`), so any total a new screen needs comes from the server.

**Surface and test rules**

- `api/v2/ops.rs`, `api/v2/specs.rs` and `api/v2/domains/*` are generator output ("do not edit by hand"); new commands and reads go in `api/v2/suite/mod.rs` (`OPS`, `suite/mod.rs:22-30`) and `suite/reads.rs` (`READS`, `reads.rs:28-110`), as party-item-data did. The wire caps strings at 512 characters and arrays at 100 items (usable-core task 0 log).
- `authority.rs` is binary-searched, so new rows are inserted in sorted order. `reach/decisions.rs` must hold exactly one sorted row per mounted command and `catalog.txt` must match (`api/v2/reach_coverage.rs:25-60, 199-225`). Ops excluded by `act_gate::excluded_reason` (`act_gate.rs:104-115`) must be `Exclude` or `NotForModel` (`reach_coverage.rs:73-94`).
- The error vocabulary is a locked set of 17 codes; refusals use `FORBIDDEN` or `FEATURE_UNAVAILABLE` with a reason token, and the web maps tokens to sentences (party-item-data PR 2 log).
- About thirty container suites build their schema from module DDL files that `include_str!` the module SQL (`documents/ddl.rs:9`, `document_delivery/ddl.rs:9`; for example `finance_documents.rs:106-127`, `finance_delivery.rs:157-180`), not from the tenant template. Shared code that touches a table from a newer migration must probe `to_regclass` first (`documents/rows.rs:1065`; party-item-data PR 3 log).

## Approaches considered

**Sender.** (a) SMTP through `lettre` behind the existing `DeliveryAdapter` (chosen): one relay per deployment, works with any provider (SES, Postmark, Zoho, a self-hosted relay) and with Mailpit in development. (b) A transactional-email HTTP API with real idempotency keys: better dedupe, but binds the product to one vendor; the adapter seam keeps it possible later. (c) Per-workspace SMTP: needs per-tenant secrets and domain verification; deferred.

**Exactly-once over SMTP.** (a) At most once per attempt with a durable per-attempt send marker, parking an unknown outcome for a person (chosen; owner decision 3). (b) At least once with a deterministic `Message-ID`: mail clients sometimes collapse duplicates, but a customer may still get two invoices. (c) Trust the lease: a crash between send and finalize resends silently. Rejected.

**Readiness seam.** (a) A process-scoped gate installed at startup (chosen): no change to the generated handlers, and each test binary chooses its gate. (b) A parameter on `service::dispatch`: would require regenerating `api/v2/domains/integrations.rs`. (c) Reading the environment on every call (the vault's way): leaves tests no seam without setting process environment variables, which races across parallel tests.

**Document facts.** (a) A separate insert-once presentation record captured in the issue transaction (chosen). (b) Add the facts to the issue snapshot: changes the snapshot shape and digest of every future document and cannot help documents already issued. (c) Read live master data at render: a reprint after a party edit would differ from what the customer received. Rejected.

**PDF.** (a) Server-side, pure-Rust PDF writer with an embedded font (chosen): deterministic, testable, works for email attachments, mobile and report export, no system binary. (b) Headless Chromium printing the HTML: heavy image, non-deterministic bytes, a browser in the worker. (c) Browser print only (today): no attachment for email and nothing for mobile.

**Cash flow.** (a) Indirect method from account movements with an explicit, append-only cash class per balance-sheet account and safe defaults (chosen): the reconciliation identity holds by double entry whatever the classes are. (b) Direct method by classifying the counter-accounts of each cash line: needs per-journal attribution of multi-leg entries; deferred.

**Budget storage.** (a) Identity row plus append-only full-set revisions and status events (chosen): every version is comparable and nothing is overwritten. (b) Editable lines with an audit trail: violates append-only history.

## Schema presence on shared paths

Code added by this spec that runs on a path an existing container suite exercises probes its new table with `to_regclass` once per transaction before touching it, as `documents/rows.rs:1065` does. The production bootstrap applies every tenant migration before serving, so in production the probe always finds the table; the probe exists for module-DDL fixtures. The response to absence is fixed per call site and never weakens a safety rule:

| Call site | New table | When absent |
|---|---|---|
| `capture_at_issue` in `issue_document` (S3) | `commercial_document_presentation` | Skip; the document gets facts later by capture-after-issue. Nothing reads `catalog_items.hsn_sac` in that case, so module DDL without `m…000161` stays valid. |
| `intents::dispatch` pins parts (S4) | `delivery_message_parts`, `delivery_pdf_artifacts` | Skip pinning; a customer-facing adapter then refuses the intent (`content_not_pinned`), so absence can never lead to a v1 body reaching a customer. |
| `worker::prepare` marker (S2) | `delivery_send_markers` | Only reached for an adapter that does not dedupe by key; refuse retryably (`schema_not_ready`) and send nothing. `RecordedSink` dedupes, so module-DDL suites never reach it. |
| Opt-out check in dispatch, requeue, resend, prepare (S6) | `party_email_preferences` | Not blocked: that table is the only place an opt-out can be recorded, so absence proves there is none. `party_email_blocked` is not called. |
| Reminder re-check in prepare (S6) | `dunning_notices` | Not a reminder: reminders are created only together with their notice. |

Each slice's DB tests run against the full tenant template (`apps/core/tests/suite_docs_email_reports_db.rs`, private Postgres through `LEDGERMIND_TEST_PG_HOST`), where every probe finds its table, and one test per row above runs the same path on a schema built from module DDL to prove the absent branch.

## Architecture by stream

### 1. Outbound email

New infrastructure module `apps/core/src/mail/` (beside `media/`, not under `finance/`, because it is transport, not a financial domain):

- `config.rs` — `MailSettings` and the pure `readiness_from(env: &impl Fn(&str) -> Option<String>) -> MailReadiness` (`Ready(MailSettings)`, `NotConfigured`, `Invalid(&'static str)`). Rules: `SMTP_HOST` and `MAIL_FROM_ADDRESS` required; `SMTP_PORT` default 587 for `starttls`, 465 for `tls`; `SMTP_SECURITY` one of `starttls` (default), `tls`, `none`; `none` only when the host is a loopback address or `localhost`, or a single-label host (no dot, a container service name) with no username and no password, else `Invalid("plaintext_remote_host")` or `Invalid("plaintext_with_credentials")`; username and password both set or both unset; addresses pass `recipients::validate_address` (`recipients.rs:114`). `SMTP_PASSWORD_FILE` is accepted as an alternative to `SMTP_PASSWORD`. `Debug` for `MailSettings` redacts the password.
- `gate.rs` — a process-scoped `OnceLock<MailGate>`. `install(MailGate)` is called once by `main.rs`, `bin/core_worker.rs` and the local runtime after computing `readiness_from` the real environment; a second install with an equal value is a no-op and with a different value returns an error. `gate()` returns the installed value or `NotConfigured` when nothing was installed. `MailGate::recording_for_tests()` is a `Ready` gate whose settings name a non-routable relay; it is only useful together with an injected `RecordedSink`, because no production path builds an `SmtpSender` from a gate that was not built from the environment.
- `compose.rs` — pure composition of a `ComposedMessage` (headers, text part, HTML part, attachments) from an `OutboundMessage`. Header values pass `header_safe` (strip nothing silently: any control character makes composition fail with `header_unsafe:<field>`); display names are encoded as RFC 2047 words; `Message-ID` is `<{provider_message_key}.{enqueue_seq}@{from_domain}>`.
- `templates.rs` — the cover and reminder templates (S4, S6). Every data-derived string goes through one `escape_html` (the same rules as `render.rs:53-55`) in the HTML part; the text part carries the raw strings. Templates take a typed context, never preformatted HTML, so a field cannot bypass escaping (Property 23).
- `smtp.rs` — `SmtpSender` implementing `DeliveryAdapter` with `lettre` (`AsyncSmtpTransport<Tokio1Executor>`, rustls, certificate verification on). A pure `classify(outcome) -> Result<SendReceipt, Failure>` maps a 2xx to `SENT` (provider ref = the relay's queue id when given), 4xx, connection and timeout errors to retryable, 5xx and authentication failures to permanent. `DeliveryAdapter` gains `fn dedupes_by_key(&self) -> bool { true }` and `fn customer_facing(&self) -> bool { false }`; `SmtpSender` returns `false` and `true`.
- `OutboundMessage` (`document_delivery/types.rs:245-267`) gains `enqueue_seq`, `from_display`, `reply_to`, `text_body`, `html_body` and `attachments: Vec<Attachment { filename, mime, bytes, sha256 }>`; `RecordedSink` records them so the existing tests keep their meaning.

Fail closed in three places: `document_delivery::service::dispatch` and `requeue` (`service.rs:95`, `171`), `resend_after_unknown`, `receivables.reminder.send` and the dunning run check `mail::gate()` before `uow::execute` and again inside the handler, returning `FEATURE_UNAVAILABLE` with `email_not_configured` or `email_config_invalid:<reason>`; `api/v2/meta.rs::availability` takes the gate and applies it to `mail::SEND_OPERATIONS`; the worker binds the delivery lane only when ready and, from S4, only with a customer-facing adapter built from the environment.

Worker binding: `DocumentDeliveryLane { adapter: Arc<dyn DeliveryAdapter> }` implements `host::PerEntityLane` and calls `worker::deliver_once`. `compose_host` takes `HostExtras { media: Option<Arc<MediaBackend>>, data_dir: Option<PathBuf>, delivery: Option<Arc<dyn DeliveryAdapter>> }` through a new `standard_host_with(registry, cfg, disabled, extras)`; `standard_host` (`compose.rs:385-392`) and `standard_host_with_media` (`compose.rs:395-405`) keep their signatures and delegate with `delivery: None`, so the local runtime keeps its extraction handler. Until S4, nothing in production passes a delivery adapter; tests pass `RecordedSink` or a scripted transport. From S4, `core_worker` and the local runtime pass `SmtpSender` when the gate is `Ready`. When not bound, the host logs `delivery lane not bound: <reason>` once and puts the reason in the heartbeat detail.

At most once (requirement 1.7): a new append-only table `delivery_send_markers (job_id, attempt_no, intent_id, enqueue_seq, entity_id, started_at, PRIMARY KEY (job_id, attempt_no))`. In `worker::prepare` (`worker.rs:88-187`), when the adapter does not dedupe by key and every other check has passed (prepare is about to return `Send`):

1. If a marker exists for `(job.job_id, job.attempts + 1)` and no `delivery_attempts` row exists for the same `(job_id, attempt_no)`, the previous holder of this attempt may have sent and did not record the outcome: return `Fail(permanent("send_outcome_unknown"))`, which dead-letters through `finalize_failed` and raises the existing work item.
2. Otherwise insert the marker (`ON CONFLICT DO NOTHING`) and return `Send`.

A recorded retryable failure writes its attempt row and increments `jobs.attempts` in the same finalize transaction, so the next claim uses a new `attempt_no` with no marker and sends normally (requirement 1.6). The prepare transaction commits before the send (`worker.rs:1-18`), so the marker is durable before the relay sees anything. A crash after the marker and before the send also parks (conservative; the UI says "may not have been sent"). A person resends with the new command `document_delivery.resend_after_unknown { intent_id, acknowledge_possible_duplicate: true }`, which refuses unless the intent is `DEAD` with `send_outcome_unknown`, re-checks opt-out, then bumps the generation through `rows::mark_requeued` (`rows.rs:449`) and enqueues a fresh job (new `job_id`, so no old marker applies). The plain `document_delivery.requeue` refuses `send_outcome_unknown` intents (`resend_requires_acknowledgement`). Adapters that dedupe by key (the fake, a future API provider) keep today's retry path unchanged.

Send-time re-check (requirement 1.10), in `worker::prepare` after the header check: for a customer-facing adapter only, no pinned parts → `Fail(permanent("content_not_pinned"))` (dead, work item, "needs a decision"); for every adapter, opted out → cancel, and reminder no longer due → cancel (both behind the schema probe, so module-DDL suites are unaffected). Content pinning lands in S4 and the opt-out and reminder checks in S6. Cancel is a new `rows::mark_cancelled` (`QUEUED → CANCELLED`, legal at `000129…sql:74`) plus an attempt row `FAILED_PERMANENT` with code `withdrawn:<reason>`, and the job completes through `queue::complete` (`jobs/queue.rs:300`) rather than `queue::fail`, so no dead letter and no work item. The delivery history shows "Not sent: customer opted out" or "Not sent: invoice paid".

### 2. Document facts, PDF and email content

**Sender profile.** Table `sender_profile_revisions` (shape and append-only triggers copied from `tax_profile_revisions`, `m20261018_000154…sql:1-28`); command `commercial.sender_profile.save` (`entity:manage`), read `commercial/get_sender_profile`. Snapshot fields: `business_name`, `address_lines[≤4]`, `city`, `state_code`, `postal_code`, `country`, `phone`, `reply_to_email`, `footer_note` (≤512 chars). Reply-to is validated like a recipient address.

**Presentation facts.** Table `commercial_document_presentation` (insert once per `header_id`; UPDATE and DELETE rejected by trigger). New module `finance/commercial/documents/presentation.rs`:

- `build_facts(tx, header, snapshot) -> PresentationFacts` reads the seller (latest sender profile revision, `legal_entity_profile.legal_name`, the active GST registration number from the tax registrations store, `apps/core/src/tax/registrations.rs`), the buyer (party display name; `BILLING` address, else `REGISTERED`; primary tax identity; GSTIN state through `master_data::validate`), place of supply (buyer GSTIN state, else billing address state, else seller state, with the source recorded), and per line `hsn_sac` and `tax_category` from `catalog_items` (party-item-data PR 5). Every field that has no source is left empty and its name is added to `missing: [..]` (sorted). Building facts never fails for missing data; it fails only on a storage error. Facts are canonical JSON; `facts_digest` is its SHA-256.
- `capture_at_issue` is called from `issue_document` (`documents/issue.rs:211`) after the snapshot is written, for receivable-side kinds only, inside the same transaction, behind the schema probe. It adds rows; it changes neither the snapshot nor its digest.
- Read `commercial/preview_presentation_gaps?header_id=` (draft) returns the `missing` list that issuing would record, so the issue screen can warn before the issue (requirement 2.2). It writes nothing.
- Documents issued earlier get facts through the command `commercial.document.capture_presentation { header_id }` (`invoice:issue`), kind `CAPTURED_AFTER_ISSUE`. Dispatch calls the same capture when facts are missing. A read never writes: the PDF read for a document with no facts returns `FEATURE_UNAVAILABLE presentation_not_captured`, and the web client runs the capture command and retries once.

**PDF.** New module `apps/core/src/pdf/`:

- `model.rs` — a pure page model (text runs, tables, key-value blocks) with deterministic pagination (fixed A4 page, fixed margins, line breaking by measured glyph advance).
- `font.rs` — one embedded OFL-licensed sans family (Noto Sans regular and semibold TTF, vendored under `apps/core/assets/fonts/` with `OFL.txt`), `covers(text) -> Result<(), Vec<char>>`.
- `writer.rs` — wraps the PDF crate (spike in slice S4 chooses `krilla` or `pdf-writer` + `subsetter`, exact-pinned; acceptance is Property 7). No creation or modification date, a document ID derived from the content inputs, subset font embedding, no compression randomness.
- `document.rs` — template `ledger/commercial-document-pdf` v1: title by kind and GST status (requirement 2.5), seller and buyer blocks ("not on file" for each missing fact), facts table (number, issue date, due or valid-until date, place of supply, original invoice for a credit note), lines (description, HSN/SAC, quantity, unit price, net, tax components, gross), totals, memo, sender footer note. Every amount is the snapshot string.
- `report.rs` — template `ledger/report-pdf` v1 over a `ReportTable` (stream 3).

Storage: emailed PDFs are stored (what the customer received is evidence) in `delivery_pdf_artifacts (artifact_id, entity_id, header_id, render_template, template_version, locale, content_hash, bytes BYTEA ≤ 5 MiB, evidence_id NOT NULL REFERENCES evidence_objects, created_command_id, created_at, UNIQUE (entity_id, render_template, template_version, locale, content_hash))`, append-only, with a trigger forbidding any change (including `entity_id`). The evidence object is recorded through `evidence::objects::record` (`evidence/objects.rs:127`) exactly as `intents::ensure_artifact` does for the HTML artifact (`intents.rs:104`). Downloads render on demand and are not stored.

**Email content.** Table `delivery_message_parts` (insert once per intent): template id and version, subject, text body, HTML body, attached PDF artifact (nullable: a reminder whose PDF cannot render has none, requirement 2.6), parts hash. `intents::dispatch` (`intents.rs:189`) renders the cover (`mail/templates.rs`, `ledger/document-email` v1) and the PDF and pins both before enqueueing. `document_delivery.requeue` pins parts when an intent has none (the backlog case) after re-checking opt-out, so a person's requeue sends current content and never the v1 body. `worker::prepare` builds the `OutboundMessage` from the pinned parts. An intent with no parts row is sent with its v1 HTML body only through an adapter that is not customer-facing (`RecordedSink`); a customer-facing adapter parks it (`content_not_pinned`). Cover text: greeting with the buyer name, the document kind and number, gross total and due date as exact strings, the sender's footer note, and the footer from requirement 3.4.

**Binary reads.** A new helper `wire::read_bytes` (same authentication, tenant routing and read-only transaction as `wire::read_tx`) returns a body with its content type, `Content-Disposition`, and `ETag` set to the SHA-256. Route `GET /api/v2/finance/reads/commercial/document_pdf?header_id=` (document read capabilities, as `preview_totals` checks at `suite/reads.rs:860`). `packages/api-client` gains `requestBytes`.

**Delivery history read.** `integrations/list_document_deliveries?header_id=` (suite read): intents for the document with recipient, purpose, state, attempts, last failure code and reason, delivered time, a `needs_decision` flag for `send_outcome_unknown` and `content_not_pinned`, and the cancellation reason for `CANCELLED`.

### 3. Opt-out, reminders and dunning

**Preferences.** Table `party_email_preferences` (append-only events: `party_id`, `scope` `REMINDERS|ALL`, `action` `OPT_OUT|OPT_IN`, `reason`, `recorded_at`, `seq BIGSERIAL`). The command `commercial.party.email_preference.set { party_id, scope, action, reason }` (`party:write`) records every event on `resolve_party(party_id)` (`m20261119_000160…sql:48`), so opt-ins and new opt-outs always land on the survivor. SQL function `party_email_blocked(party uuid, scope text) RETURNS boolean`: for each requested scope (`ALL`; for `REMINDERS`, both `REMINDERS` and `ALL`), true when some member `m` of `party_family(party)` has an `OPT_OUT` event `e` in that scope that is the latest event of `m` in that scope, and no `OPT_IN` in that scope is recorded on `resolve_party(party)` with `seq` greater than `e.seq`. A merge records no event, so it never clears a block; a person reverses an inherited block by recording an opt-in on the survivor. Read `commercial/get_email_preferences?party_id=` returns the effective state per scope and, for an inherited block, the merged party's name and the event that caused it. Callers probe `to_regclass('party_email_preferences')` first (schema-presence table).

**Notices.** Table `dunning_notices` (append-only): `stage_key` `S1`..`S6` or `MANUAL`, `policy_version`, `run_date`, `status` `QUEUED` or `SKIPPED`, `skip_reason`, `attachment_omitted` reason, pinned `open_amount` and `currency`, `intent_id`. Partial unique indexes: one notice per (open item, stage) for stages, one per (open item, run date) for manual; index on `intent_id`.

**Manual reminder.** Command `receivables.reminder.send { open_item_id, recipient_channel_id? }` (`invoice:issue`). The run date is the entity's local date in `legal_entity_profile.accounting_timezone` (`finance/context/entity.rs:31`), computed in the handler; no date is accepted from the caller. Lock order: read the open item without a lock to learn its `header_id`, lock the header `FOR UPDATE` (`doc_rows::get_header_for_update`, the same call dispatch makes, `intents.rs:196-198`), then lock the open item `FOR SHARE` and re-verify it still belongs to that header; then check requirement 3.5, capture facts if missing, render `ledger/reminder-email` v1 (tone `FRIENDLY` for manual) with the pinned open amount (`format_money` of `ar_open_items.open_amount` in this transaction) and due date, attach the invoice PDF when `pdf::font::covers` passes (otherwise record `attachment_omitted:unsupported_glyphs`), dispatch through `intents::dispatch` with purpose `RMD-M-<yyyymmdd>`, and write the notice. All in one `uow` transaction. A second call on the same local date hits the manual notice's unique index first and returns the existing notice and intent.

**Policy.** Tables `dunning_policy_revisions` (append-only, like the sender profile) and `dunning_policy_activations` (append-only events; the latest decides). Commands `receivables.dunning.policy.save | activate | deactivate` (`entity:manage`). `act_gate::excluded_reason` gains the prefixes `receivables.dunning.policy.`, `commercial.sender_profile.` and `commercial.party.email_preference.` and the exact op `receivables.dunning.run`, so no AI path can reach them even through a generic tool (stricter only; owner decision 15).

**Stage selection.** Pure `receivables::dunning::select(policy, facts, as_of, recorded: &[StageKey]) -> Selection { send: Option<StageKey>, supersede: Vec<StageKey>, skip: Option<(StageKey, SkipReason)> }`. Facts: lifecycle, open amount, dispute state, promised date, opted-out flag, has-email flag, due date.

**Run.** Internal operation `receivables.dunning.run { as_of, page }`:

- Not mounted on any route. It is listed in a new `suite::INTERNAL` that `meta.rs` chains into the capability report as internal (as `ops::INTERNAL` is, `meta.rs:101-105`), has an authority row (`invoice:issue`), and the service refuses any context whose principal is not the configured worker principal (`HostConfig.principal`, `jobs/host.rs:80-81`) with `FORBIDDEN internal_worker_operation`. Reach `NotForModel`; caught by `excluded_reason`.
- Idempotency key `worker:dunning:<entity>:<as_of>:<page>`. Each page selects up to 100 open items that have a stage due on `as_of` and no notice for it, ordered by `header_id, open_item_id` (the lock order), so the notices written by earlier pages are the cursor. A replay of page k returns its stored receipt and sends nothing. The lane stops when a page reports `eligible = 0`.
- Per item, inside a savepoint (`DatabaseTransaction::begin` on the command transaction): lock header then open item as the manual path does, run `select`, write `SKIPPED` notices for superseded and skipped stages, and for a send run the pure pre-checks (header safety, stored address syntax, glyph coverage for the attachment), then render and dispatch exactly as the manual path. A domain refusal rolls back to the savepoint and records `SKIPPED send_failed:<reason>` with a work item; a storage error aborts the page (retried on the next tick under a new attempt of the same key, which `uow` treats as a fresh execution because nothing committed).
- Lane `ReceivablesDunning` in `compose_host` (bound only when mail is ready and a delivery adapter is bound) runs once per entity per day after the policy's send hour in the entity's accounting timezone, paging until a page finds nothing eligible.

### 4. Numbering, quotes, credit notes, recurring

**Numbering.** Read `commercial/list_document_series`. The web `NumberingSeriesDialog` proposes `INV/`, `QT/`, `CN/` with `CONTINUOUS`, `STRICT`, start 1, and submits `commercial.document_series.upsert` (existing; `policy:manage`; reach `Exclude`, `decisions.rs:83`). S8 adds a guard in `upsert_series` (`documents/service.rs:183`) and in `fiscal_year_key` on the issue path (`issue.rs:187-203`): `PER_FISCAL_YEAR` is refused with `FORBIDDEN numbering_scope_unsupported`, replacing today's storage error (36-character key into `VARCHAR(15)`) or the later `document_number` collision. For India the dialog warns when `prefix.len() + 7 > 16` (room for 9,999,999 documents; the number is prefix plus unpadded sequence, `rows.rs:791`); the prefix accepts letters, digits, `/` and `-`.

**Quotes.** Read `commercial/list_quotes` (cursor; derived status in SQL with the entity's local date as a parameter; `emailed` from `delivery_intents`; `converted_invoice_id` from `ar_document_conversions`). The pure `quote_status(header_status, converted, valid_until, today)` lives in Rust (`documents/quotes.rs`) and TypeScript; the Rust proptest is canonical (Property 12) and writes nothing, while a shared table fixture (`apps/core/tests/fixtures/quote_status.json`) is read by a Rust example test and a vitest so the two implementations agree. Commands reused: `commercial.document.draft | update | discard | issue | void`, `receivables.quote.convert`, `document_delivery.dispatch`. Conversion change: `conversions.rs:107` sets `due_date: None`, so the invoice's due date and early discount come from its payment terms at issue (`issue.rs:644-670`) unless a person sets one on the draft. Drafts already converted keep whatever they hold (drafts are editable; nothing issued changes).

**Credit notes.** Guard in `documents/corrections.rs` (and the issue path for `CREDIT_NOTE` with an original): lock the original header `FOR UPDATE`, sum `gross_total` of `ISSUED` credit notes with that `original_header_id`, and per original line sum credited quantity over lines whose `source_line_ref` is that line; refuse `credit_exceeds_original:<remaining_gross>` or `credit_line_exceeds:<line_id>`. Applies to credit notes issued from now on; existing ones count toward the total. Reads `commercial/list_credit_notes` (with unapplied credit from the credit settlement source) and `commercial/credit_remaining?original_header_id=` (remaining gross and per-line remaining quantity). Apply uses `corrections.credit.apply`.

**Recurring.** Reads `projects/list_recurring_templates` and `projects/list_recurring_occurrences` (cursor, entity-scoped). `create_occurrence_draft` (`recurring.rs:1046-1100`) reads optional `catalog_item_id`, `tax_code`, `account_id`, `uom_code` and `discount_percent` from each spec line; `create_template` and `add_version` validate them (`recurring_line_invalid:<index>:<field>`). `list_headers` (`suite/reads.rs:231-262`) adds `recurring_template_id` through `proj_recur_occurrences.draft_header_id`.

### 5. Reports

**Basis.** On the canonical lane, `accounting/service.rs::bound_clauses` (`service.rs:440-462`) bounds on `e.accounting_date`, activity sums use `functional_debit`/`functional_credit`, and `canonical::balance_expr` (`canonical.rs:90-98`, used at `service.rs:127` and `:499`) sums `functional_debit - functional_credit`, so one response never mixes bases. The legacy lane (`projected_ledger_entries`, which has no accounting date) is unchanged, so the GraphQL golden fixtures (legacy lane) are unaffected. Entity selection for these existing statements stays `canonical::scope` (deferred, see requirements).

**Entity and book for new reads.** Cash flow, budget-vs-actual, budget prefill and their exports never call `canonical::scope`. Cash flow reads `book_journal_lines` for `context::books::active_primary_book(tx, ctx.entity_id())`; budget reads use the budget's stored `entity_id` and `book_id`, and the read refuses (`NOT_FOUND`) a budget whose entity is not the binding's.

**Cash flow.** Table `cash_flow_account_classes` (append-only; latest per book and account wins). Command `reporting.cash_flow.classify { account_id, cash_class }` (`period:close`). Pure fold `finance/reporting/cash_flow.rs::statement(accounts: &[AccountMovement], classes) -> CashFlowStatement` over per-account opening balance and period movement (functional, by accounting date): net profit = −Σ income-statement movement; each non-cash balance-sheet account contributes −movement to its section; net change = Σ cash-account movement; start and end cash from opening balances. Reads `reporting/cash_flow?start&end` and `reporting/list_cash_classes` (effective class and its source per balance-sheet account).

**Exports.** `finance/reporting/export.rs` builds a `ReportTable { title, columns, rows, notes }` per report on the server with the same labels and strings as `apps/web/src/features/reports/model.ts`, calling the same service functions the screen's reads call, so an export shows what the screen shows. A shared fixture set (`apps/core/tests/fixtures/report_tables/*.json`, read by a Rust example test and a vitest) proves the two builders and the two CSV writers agree; the comparison strips exactly one leading BOM from the server output. CSV writer: a UTF-8 BOM followed by exactly `tableToCsv`'s output (quote every field, defuse `= + - @ TAB CR` leads except plain amounts, CRLF). Route `GET /api/v2/finance/reads/reporting/export?report=&format=csv|pdf&…` through `wire::read_bytes`, `report:export`, cap 10,000 rows.

**Budgets.** Tables `gl_budgets` (identity: entity, book, fiscal year, name; immutable), `gl_budget_revisions` (append-only, full line set per revision, `lines_digest`), `gl_budget_lines` (append-only; `(budget_id, revision, account_id, fiscal_period_id)` key; `NUMERIC(28,4)`), `gl_budget_status_events` (append-only; `DRAFT → ACTIVE → RETIRED`). Lines travel grouped by account (`[{ account_id, amounts: [one per period] }]`), so one command carries up to 100 accounts (the wire's array cap); more is refused with `budget_too_many_accounts` (owner decision 13). Commands `reporting.budget.create | revise | set_status` (`period:close`). Reads `reporting/list_budgets`, `reporting/get_budget`, `reporting/budget_vs_actual`, `reporting/budget_prefill` (prior-year actuals, optional exact uplift), `reporting/preview_budget` (POST read: totals and validation for an unsaved grid, since the web never sums money) and `reporting/preview_budget_import` (POST read for CSV rows, like `preview_party_import`).

## Migrations (all new files; numbers taken at merge time, next free after `main`)

| Slice | Migration | Contents |
|---|---|---|
| S2 | `delivery_send_markers` | `delivery_send_markers (job_id, attempt_no, intent_id, enqueue_seq, entity_id, started_at, PRIMARY KEY (job_id, attempt_no))`, index on `intent_id`, append-only trigger |
| S3 | `document_presentation` | `sender_profile_revisions`, `commercial_document_presentation` (insert-once, `missing` array), index `commercial_headers_v2 (entity_id, original_header_id)` if absent |
| S4 | `delivery_pdf_and_parts` | `delivery_pdf_artifacts` (entity-scoped unique content key, `evidence_id NOT NULL REFERENCES evidence_objects`, BYTEA size CHECK, guard trigger), `delivery_message_parts` (insert-once per intent, nullable PDF artifact) |
| S6 | `email_preferences_and_notices` | `party_email_preferences`, function `party_email_blocked`, `dunning_notices` with partial unique indexes and an `intent_id` index |
| S7 | `dunning_policies` | `dunning_policy_revisions`, `dunning_policy_activations` |
| S12 | `cash_flow_classes` | `cash_flow_account_classes` |
| S14 | `gl_budgets` | `gl_budgets`, `gl_budget_revisions`, `gl_budget_lines`, `gl_budget_status_events` |

Every new table is appended to the extra-table list in `tests-container/tests/schema_diff.rs:132-150`. No existing column or CHECK constraint changes. Money columns are `NUMERIC(28,4)`; every history table rejects UPDATE, DELETE and TRUNCATE by trigger.

## Correctness properties

Each property maps to exactly one property-based test (proptest, at least 100 cases, no deadline) whose doc comment cites "Property N … Validates: Requirements X.Y". The test named after each property is the canonical one; other tests in a slice are example tests and do not cite a property.

- **Properties 1 to 5** are withdrawn: they described the SMTP gate, headers, reply codes and send markers.
- **Property 6: Frozen presentation.** For any issued document and any subset of missing inputs (sender profile, buyer address, GST registration, HSN/SAC), the issue succeeds, the facts record exactly the missing fields, and after capture any sequence of party, address, tax-identity, item and sender-profile edits leaves the facts row and the rendered PDF bytes unchanged; a second capture is a no-op; the issue snapshot digest is identical with and without capture. Test: `documents_out_db.rs::property_6`. Validates: Requirements 2.2, 2.3.
- **Property 7: Deterministic document PDF.** For any snapshot and facts, rendering twice yields identical bytes, and the page contains every printed amount and no internal identifier. Test: `documents_out::pdf` unit proptest. Validates: Requirements 2.4, 2.5.
- **Property 8: Glyph coverage.** Rendering fails with `unsupported_glyphs` exactly when some character is outside the embedded font, and the error lists exactly those characters. Test: `documents_out::pdf::font` unit proptest. Validates: Requirement 2.6.
- **Property 9: Opt-out scope.** For any party family built by any sequence of merges, and any sequence of opt-out and opt-in events recorded through the command (so on the survivor at the time) interleaved with those merges: `party_email_blocked(p, ALL)` is true exactly when some member's latest `ALL` event is `OPT_OUT` and no `ALL` opt-in on the current survivor is later than it; `party_email_blocked(p, REMINDERS)` is true exactly when that holds or the same rule holds for `REMINDERS`; the result is the same for every member of the family; a merge alone never turns a true result false; no event is ever updated or deleted. Test: `documents_out_db.rs::property_9`. Validates: Requirements 3.1, 3.2, 3.3.
- **Property 10: Stage selection.** For any policy, item facts, date and latest recorded stage, `select` sends at most one stage, the latest that is due and later than the recorded one; it sends nothing when the item is not open, at or below the minimum, disputed, promised on or after the date, opted out or without email; every earlier due stage it overtakes is superseded; and a recorded stage is never chosen again on a later date. Test: `documents_out::dunning` unit proptest. Validates: Requirements 4.3, 4.4, 4.5.
- **Property 11: Run idempotency and isolation.** For any set of open items (more than one page's worth, some of which fail a domain pre-check), any number of page runs and replays on the same date, and open items added between pages: each (open item, stage) has at most one notice; a replayed page returns its original receipt and creates nothing; the final notices and intents equal those of a single uninterrupted run over the items present at each page's start; each failing item has exactly one `SKIPPED send_failed` notice and every other item is unaffected; two manual reminders on the same local date yield one notice and one intent. Test: `documents_out_db.rs::property_11`. Validates: Requirements 3.5, 4.4, 4.6.
- **Property 12: Quote status.** `quote_status` is total and returns exactly one status for every combination of header status, converted flag, valid-until date and today, and `Expired` holds exactly when not converted, issued, and valid-until is before today. Test: `documents::quotes` unit proptest. Validates: Requirement 5.4.
- **Property 13: Credit never exceeds the original.** For any invoice and any sequence of full, partial and line-referenced credit notes issued against it, including concurrent issues on two connections, the sum of issued credit-note gross never exceeds the invoice gross, the credited quantity of each line never exceeds that line's quantity, and a refused attempt changes nothing. Test: `documents_out_db.rs::property_13`. Validates: Requirement 6.2.
- **Property 14: Recurring lines carry through.** For any template version whose lines carry item, tax code, account, unit and discount, the generated draft lines hold exactly those values; for any version without those keys, the generated draft equals what the current code produces. Test: `documents_out_db.rs::property_14`. Validates: Requirement 7.3.
- **Property 15: One basis.** For any set of balanced journals with accounting dates, posting times in any order and any transaction currencies, the income statement for a range equals the sum of functional movements of lines whose accounting date is in the range, whatever their posting time, and every account's `current_balance` in the same response equals the sum of its functional movements. Test: `documents_out_db.rs::property_15`. Validates: Requirement 8.1.
- **Property 16: Cash-flow identity.** For any balanced journal set, any period and any classification, cash at start plus net change equals cash at end, and net change equals operating plus investing plus financing, exactly. Test: `reporting::cash_flow` unit proptest. Validates: Requirement 9.2.
- **Property 17: Class resolution.** For any account, the effective class is the latest explicit event when one exists, otherwise the first matching default in the order of requirement 9.3; the source reported matches the rule used. Test: `reporting::cash_flow` unit proptest (`class_resolution`). Validates: Requirements 9.3, 9.4.
- **Property 18: CSV writer.** For any report table, the server CSV is a UTF-8 BOM followed by: the header row then every row, every field quoted with inner quotes doubled, every formula-leading text cell prefixed with `'` and no plain amount altered, CRLF after every line; and every amount cell is the exact server string. Test: `reporting::export` unit proptest. (Agreement with the web `tableToCsv` is the shared-fixture example test.) Validates: Requirement 10.1.
- **Property 19: Budget arithmetic.** For any budget lines and actuals, variance equals actual minus budget exactly, variance percent is the half-even two-place rounding of variance over budget and is empty when budget is zero, totals equal the sums of their rows, and prefill with uplift u equals prior actual times (1 + u/100) rounded half-even to four places. Test: `reporting::budgets::variance` unit proptest. Validates: Requirements 11.1, 11.3, 11.4.
- **Property 20: Reach coverage.** Every command added by this spec has exactly one decision; none is `Offer`; every op caught by `excluded_reason` is `Exclude` or `NotForModel`; every person-initiated send op is `Always`; the dunning run is `NotForModel`, caught by `excluded_reason`, and absent from every router. Test: extension of `api/v2/reach_coverage.rs`. Validates: Requirements 12.1, 12.2.
- **Property 21: Budget history.** For any sequence of revisions and status changes, including stale-revision attempts, every earlier revision reads back with identical lines and digest, a stale revision is refused and changes nothing, and status only moves `DRAFT → ACTIVE → RETIRED`. Test: `documents_out_db.rs::property_21`. Validates: Requirement 11.2.
- **Property 22: Deterministic report PDF.** For any report table and generation time, rendering twice yields identical bytes, every cell string appears verbatim in the extracted text, and two renders that differ only in generation time differ only in that line's text objects. Test: `pdf::report` unit proptest. Validates: Requirement 10.2.
- **Property 23: Escaping.** For any data-derived strings, the HTML of every message contains each only in escaped form and no element that is not in the template. Test: `documents_out::message` unit proptest. Validates: Requirement 2.10.
- **Property 24: Send-time withdrawal.** For any interleaving of dispatch or reminder, opt-out and opt-in events, payment closing the item, dispute, and worker claims with a customer-facing scripted adapter: a message reaches the transport only if at its prepare the intent had pinned parts, the family was not blocked for its scope, and (for a reminder) the item was open, positive and undisputed; otherwise the intent ends `CANCELLED` with the reason (opt-out, no longer due) or `DEAD` with `content_not_pinned`, and no work item is raised for `CANCELLED`. Test: `documents_out_db.rs::property_24`. Validates: Requirements 1.5, 3.2.
- **Property 25: The page adds up.** For any exact lines, taxes and total, printed subtotal + printed taxes + rounding = printed total exactly, the printed total is within half a hundredth of the exact one, and the exact figure is shown exactly when it differs. Test: `documents_out::printed` unit proptest. Validates: Requirement 2.4 and ADR-0019.
- **Property 26: A statement adds up.** For any opening balance and movements, printed opening + printed lines = printed closing exactly. Test: `documents_out::printed` unit proptest. Validates: Requirement 2.7 and ADR-0019.
- **Property 27: Tokens.** For any tenant, link and secret, a token opens to exactly its tenant and link, and any changed byte, other secret or other length is refused. Test: `documents_out::links` unit proptest. Validates: Requirements 14.1, 14.3.
- **Property 28: One answer for every closed link.** For any mix of live, expired, revoked, unknown and forged tokens, live ones show only their own document and all others get the same status, headers and body. Test: `documents_out_db.rs::property_28`. Validates: Requirements 14.2, 14.3, 14.4.

## Slice plan

Each slice is one pull request off `main`, merged in order, with the local gate before push (`CARGO_INCREMENTAL=0` test and both clippy runs, `scripts/run-suite-counted.py` where Docker is available, web lint at zero warnings, tsc, prettier, tests, the spec token check, screenshots at 375px and 1280px light and dark for any screen). Each command slice adds its authority rows, reach rows and catalog regeneration in the same PR. DB tests use `apps/core/tests/suite_docs_email_reports_db.rs` (private Postgres through `LEDGERMIND_TEST_PG_HOST`, full tenant template, like `party_item_data_db.rs`); container tests live under `tests-container/tests/`. Any slice whose code runs on an existing shared path follows "Schema presence on shared paths" and adds the matching absent-table test.

### S1 and S2. Replaced

See "Refresh of 25 December 2026". The gateway transport, its reply classification and its dedupe on `key` exist. What S1 still needs (a pinned message, refusal when unconfigured) ships with S5.

### S3. Sender profile and presentation facts (2.1 to 2.3)

- Scope: `sender_profile_revisions`, `commercial_document_presentation`; `presentation.rs` with `missing`; capture in `issue_document` behind the schema probe; `commercial.sender_profile.save`; `commercial.document.capture_presentation`; reads `get_sender_profile`, `get_presentation_facts`, `preview_presentation_gaps`.
- Files: `finance/commercial/documents/{presentation,issue,mod}.rs`, `finance/commercial/master_data/` (read helpers only), `api/v2/suite/{mod,reads}.rs`, authority, reach, schema_diff.
- Migrations: `document_presentation`.
- Tests: Property 6; issue snapshot digest unchanged (`finance_document_math.rs` and the documents container suites green through the probe's absent branch); absent-table test; capture idempotent; tenant isolation.
- UI: none (settings screen and issue warning in S5).

### S4. PDF, email content and production binding (1.8, 1.10a, 2.4 to 2.6, 2.8, 2.11)

- Scope: `pdf` module and font; document template; cover template with escaping; `delivery_pdf_artifacts` (entity-scoped, evidence-backed), `delivery_message_parts`; dispatch and requeue pin cover and PDF; prepare builds multipart messages and parks unpinned intents for a customer-facing adapter; `core_worker` and the local runtime pass `SmtpSender` to `standard_host_with` when the gate is ready; `wire::read_bytes`; `document_pdf` read; `requestBytes` in the API client.
- Files: `apps/core/src/pdf/{mod,model,font,writer,document}.rs`, `apps/core/assets/fonts/{NotoSans-Regular.ttf,NotoSans-SemiBold.ttf,OFL.txt}`, `apps/core/src/mail/templates.rs`, `finance/integrations/document_delivery/{intents,worker,rows,types,service}.rs`, `apps/core/src/bin/core_worker.rs`, `apps/core/src/local/embedded.rs`, `api/v2/wire.rs`, `api/v2/suite/{mod,reads}.rs`, `packages/api-client/src/`, `apps/core/Cargo.toml` (PDF crate, exact pin, chosen by the spike).
- Migrations: `delivery_pdf_and_parts`.
- Tests: Properties 7, 8, 23; DB test that a dispatched intent's parts and PDF are pinned with an evidence object and a retry sends identical bytes (`RecordedSink` records the attachment hash); DB test that a pre-existing `QUEUED` intent with no parts is parked `content_not_pinned` by a customer-facing adapter and that a requeue pins parts; the parts-absent branch; Mailpit container test reads the attachment back and compares its SHA-256.
- UI: none (S5). Release note: the first deploy with SMTP configured parks any backlog for a decision; nothing old is sent.

### S5. Send, download and history on screen (2.2 warning, 2.7, 2.9, 2.10)

- Scope: shared `features/sales/` components: `SendDocumentDialog` (recipient picker over the party's email channels, preview of subject, cover and attachment name, confirm; "send again" uses purpose `RESEND-<n>`), `DeliveryHistory` (including "Needs a decision" and "Not sent" reasons), `DownloadPdfButton` (runs capture when needed), `EmailNotConfiguredNotice`, `MissingFactsNotice` on the draft issue step (from `preview_presentation_gaps`); settings section for the sender profile; invoice detail and issued pages wired; honest copy replaces `InvoiceIssuedPage.tsx:164`. Read `integrations/list_document_deliveries`.
- Files: `apps/web/src/features/sales/{SendDocumentDialog,DeliveryHistory,DownloadPdfButton,EmailNotConfiguredNotice,MissingFactsNotice,api,model}.ts(x)`, `apps/web/src/features/money-in/{InvoiceDetailPage,InvoiceIssuedPage,InvoiceNewPage}.tsx`, `apps/web/src/features/settings/{SettingsPage,SenderProfileSection}.tsx`, `apps/core/src/api/v2/suite/reads.rs`.
- Migrations: none.
- Tests: web component tests for every state (loading, empty, error, no access, not configured, sent, failed, needs a decision, not sent) and the resend acknowledgement; DB test for the history read; screenshots 375 and 1280, light and dark.
- UI: Radix dialog from `@finops/ui/primitives`, one primary action ("Send"), status as text plus Lucide icon.

### S6. Email preferences, manual reminders and send-time checks (1.10b-c, 3.1 to 3.5)

- Scope: `party_email_preferences`, `party_email_blocked`, `dunning_notices`; `commercial.party.email_preference.set`; opt-out check in dispatch, requeue and `resend_after_unknown` (refuse) and in `worker::prepare` (cancel); reminder re-check in prepare; `rows::mark_cancelled`; `receivables.reminder.send` with server-derived date and header-first locking; reminder template; `act_gate::excluded_reason` prefixes; reads `commercial/get_email_preferences`, `receivables/list_dunning_notices`.
- Files: `finance/commercial/master_data/email_preferences.rs`, `finance/receivables/{reminders,dunning}.rs`, `apps/core/src/mail/templates.rs`, `finance/integrations/document_delivery/{intents,service,worker,rows}.rs`, `finance/copilot/act_gate.rs`, `api/v2/suite/{mod,reads}.rs`, authority, reach, schema_diff; web `features/contacts/PartyRecordPage.tsx` (email section), `features/sales/SendReminderDialog.tsx`, invoice detail.
- Migrations: `email_preferences_and_notices`.
- Tests: Properties 9 and 24; manual reminder pins the open amount, attaches or omits the PDF per 2.6, and deduplicates per local date (DB); refused for disputed, closed and opted-out items; absent-table tests for both probes; lock-order test (reminder and void on two connections never deadlock); web tests; screenshots.
- UI: party record "Email" section with opt-out state in words, an inherited block named with its source party, a reason field, opt-in on the survivor, and history.

### S7. Dunning schedule (4.1 to 4.7)

- Scope: `dunning_policy_revisions`, `dunning_policy_activations`; policy commands; pure `select`; internal `receivables.dunning.run` (paged, savepoint per item, worker principal only); `suite::INTERNAL` and its capability-report entry; `ReceivablesDunning` lane; reads `receivables/get_dunning_policy`, notices by party and by invoice.
- Files: `finance/receivables/dunning.rs`, `finance/jobs/compose.rs`, `api/v2/suite/{mod,reads}.rs`, `api/v2/meta.rs`, `finance/copilot/act_gate.rs`, authority, reach, schema_diff; web `features/settings/RemindersSection.tsx`, notices on invoice and party pages.
- Migrations: `dunning_policies`.
- Tests: Property 10; Property 11; container test `tests-container/tests/finance_dunning.rs` runs the lane with Mailpit across a simulated gap of days and asserts one email per item, including a customer whose name the font cannot draw (sent without attachment); the run is refused for a non-worker principal and has no route; tenant isolation; the policy commands and the run are refused for an AI origin by the gate.
- UI: policy editor with the default ladder prefilled, inactive until "Turn on reminders"; a sample of who would be reminded today (read-only preview from the same `select`).

### S8. Numbering and quotes (5.1 to 5.6)

- Scope: `list_document_series`, `list_quotes`, `quote_status`; `numbering_scope_unsupported` guard in `upsert_series` and `fiscal_year_key`; conversion `due_date: None`; numbering dialog; quotes list, editor (shared line editor extracted from `InvoiceNewPage.tsx`), detail with issue, send, PDF, convert and void.
- Files: `api/v2/suite/reads.rs`, `finance/commercial/documents/{quotes,service,issue}.rs`, `finance/receivables/conversions.rs`, `apps/core/tests/fixtures/quote_status.json`; web `features/sales/{NumberingSeriesDialog,LineEditor}.tsx`, `features/sales/quotes/{QuotesPage,QuoteEditorPage,QuoteDetailPage,model}.ts(x)`, `features/money-in/InvoiceNewPage.tsx` (uses `LineEditor`), `app/routes.tsx`, `app/nav.ts`.
- Migrations: none.
- Tests: Property 12 (Rust); the shared fixture test in Rust and vitest; DB tests for both reads; DB test that `PER_FISCAL_YEAR` is refused at upsert and at issue with no counter or header written; DB test that a converted invoice's due date and early discount come from its terms (`finance_receivables.rs` conversion tests stay green); web tests for every state; end-to-end in the browser: create series, quote, send, convert, issue invoice.
- UI: routes `/app/money/quotes`, `/new`, `/:id`, `/:id/edit`.

### S9. Credit notes (6.1 to 6.6)

- Scope: over-credit guard; `list_credit_notes`, `credit_remaining`; credit note list, partial and independent flows, apply dialog, detail with PDF and send; the invoice change dialog links to the partial flow.
- Files: `finance/commercial/documents/{corrections,issue}.rs`, `api/v2/suite/reads.rs`; web `features/sales/credit-notes/{CreditNotesPage,CreditNoteNewPage,ApplyCreditDialog,CreditNoteDetailPage,model}.ts(x)`, `features/money-in/InvoiceChangeDialog.tsx`, routes.
- Migrations: none (the index on `original_header_id` ships in S3).
- Tests: Property 13; existing correction container tests stay green; web tests; screenshots.
- UI: line picker shows remaining quantity per line; the computed credit comes from `preview_totals`.

### S10. Recurring invoices (7.1 to 7.5)

- Scope: template and occurrence reads; line carry-through and validation; recurring UI; recurring badge on drafts.
- Files: `finance/projects/recurring.rs`, `api/v2/suite/reads.rs` (two reads plus the `list_headers` column); web `features/sales/recurring/{RecurringPage,RecurringEditorPage,RecurringDetailPage,model}.ts(x)`, `features/money-in/DraftInvoices.tsx`, routes.
- Migrations: none.
- Tests: Property 14; existing projects recurring tests stay green; web tests; screenshots.
- UI: frequency, start, end or cycles, renewal; "Change amounts from" adds a version; suspend, resume and cancel with a confirmation stating the first affected period. A no-access state for people without `policy:manage`.

### S11. Report basis (8.1, 8.2)

- Scope: canonical-lane bounds on accounting date; functional amounts for activity and for `canonical::balance_expr`; the basis note on the reports screen.
- Files: `apps/core/src/accounting/{service,canonical}.rs`, `apps/web/src/features/reports/ReportsPage.tsx`.
- Migrations: none.
- Tests: Property 15; `finance_sme_reports.rs` and the golden parity suite stay green; perf invariants in `perf_bench.rs` re-run (the index `idx_book_journal_lines_book (book_id, accounting_date)` already exists, `m20261002_000117…sql`).
- UI: one line of text under the period control.

### S12. Cash-flow statement (9.1 to 9.4)

- Scope: `cash_flow_account_classes`; classify command; pure fold; `cash_flow` and `list_cash_classes` reads resolving the binding's entity and its primary book; report kind and a "Cash classes" dialog.
- Files: `finance/reporting/{mod,cash_flow}.rs`, `api/v2/suite/{mod,reads}.rs`, authority, reach, schema_diff; web `features/reports/{ReportsPage,model,api}.ts(x)`, `features/reports/CashClassesDialog.tsx`.
- Migrations: `cash_flow_classes`.
- Tests: Properties 16 and 17; a DB example test against a real schema with two entities proving the read uses the binding's entity; web tests; screenshots.
- UI: sections as a table with tabular numerals; accounts on a default class listed under the statement with "Change".

### S13. Report export (10.1 to 10.4)

- Scope: server `ReportTable` builders, CSV writer (BOM plus `tableToCsv` format), report PDF template, export route; shared fixtures; web export menu (CSV, PDF) replacing the on-screen CSV.
- Files: `finance/reporting/export.rs`, `apps/core/src/pdf/report.rs`, `api/v2/suite/mod.rs` (route), `apps/core/tests/fixtures/report_tables/`; web `features/reports/{ReportsPage,csv}.ts(x)`, `features/reports/ExportMenu.tsx`.
- Migrations: none.
- Tests: Properties 18 and 22; the shared-fixture agreement test (Rust and vitest, one leading BOM stripped); size cap; capability refusal.
- UI: Radix dropdown "Export" with "CSV" and "PDF"; print stays.

### S14. GL budgets backend (11.1 to 11.4)

- Scope: budget tables, commands, reads (entity and book from the budget and the binding), CSV import preview, prefill, preview totals.
- Files: `finance/reporting/budgets/{mod,types,rows,service,variance,import}.rs`, `api/v2/suite/{mod,reads}.rs`, authority, reach, schema_diff.
- Migrations: `gl_budgets`.
- Tests: Properties 19 and 21; tenant and entity isolation (a budget of entity B is never compared with entity A's actuals); idempotent replay; only revenue and expense accounts accepted.
- UI: none (S15).

### S15. Budgets UI and budget-vs-actual (11.1 to 11.4, screens)

- Scope: budgets list, editor grid (accounts by periods, text decimal inputs, totals from `preview_budget`), prefill and CSV import with preview, status changes, revision history; budget-vs-actual report kind with export.
- Files: web `features/reports/budgets/{BudgetsPage,BudgetEditor,BudgetImportDialog,model,api}.ts(x)`, `features/reports/ReportsPage.tsx`, routes.
- Migrations: none.
- Tests: web tests for every state; budget-vs-actual table model tests; screenshots (the grid scrolls inside its own region at 375px; the page never scrolls sideways).
- UI: favourable or unfavourable stated in words with an icon.

### S16. Mobile parity (13.1, 13.2; optional)

- Scope: send and share PDF on invoice detail; cash flow and budget-vs-actual on reports.
- Files: `apps/mobile/src/screens/money/InvoiceDetailScreen.tsx`, `apps/mobile/src/app/(app)/reports.tsx`, `packages/ui-native` (only existing components).
- Migrations: none.
- Tests: jest component tests; `npx expo export --platform android` smoke.
- UI: may move to the Phase 3 mobile parity work if the owner prefers.

### S17. End-to-end verification and documentation

- Scope: browser scenario against a local stack with Mailpit; endpoint documentation in `docs/finance-os/contracts/v1/` beside `usable-core-endpoints.md`; roadmap progress lines; AGENTS.md env list; spec Progress Log.
- Scenario: set sender profile → issue invoice → send → message in Mailpit with PDF whose hash matches the stored artifact → opt a second customer out of reminders → activate reminders → run the worker once with a date past due → one reminder for the first customer, none for the second → quote → send → convert (invoice due date from terms) → issue → partial credit note → apply → recurring template generates a draft with its tax code → cash flow reconciles → CSV and PDF export → budget-vs-actual.

## Owner decisions (defaults taken)

Each default is the safer choice; changing it is a small, contained change.

1. **Transport:** SMTP through `lettre`, one relay per deployment, configured by `SMTP_*` and `MAIL_FROM_*` variables. Unset means fail closed everywhere. No per-workspace SMTP. Plaintext only to loopback or a credential-less container host.
2. **Sender identity:** `From` is always the deployment address (avoids spoofing customers' domains); the workspace's business name is the display name and its reply-to address receives replies.
3. **Crash during a send:** at most once per attempt whose outcome is unknown. An unknown outcome parks for a person, who resends with an explicit "may arrive twice" acknowledgement. Recorded retryable failures retry automatically. Alternative: at least once with a stable Message-ID.
4. **Opt-out:** recorded by staff only; the email footer asks the recipient to reply. No public unsubscribe link (keeps `GET /health` the only unauthenticated route). Scopes `REMINDERS` and `ALL`. After a merge, any member's opt-out blocks the family until a person records an opt-in on the survivor.
5. **Reminders are off by default.** The suggested ladder when a person turns them on: 3 days before due (friendly), 1, 7, 15 days after (firm), 30 days after (final); minimum open amount 0; send hour 10:00 in the workspace timezone; catch-up sends only the latest due stage.
6. **Money on customer documents shows four decimals** (`format_money`), as everywhere else. Two-decimal presentation for INR would need an ADR amending the invariant.
7. **PDF:** server-side, pure-Rust writer, embedded Noto Sans (Latin and the rupee sign). Text the font cannot draw fails closed for a document send (browser print offered); reminders go out without the attachment. Indic shaping is deferred.
8. **Facts beside the snapshot:** presentation facts are frozen at issue in their own insert-once record; missing facts never block an issue and are shown as "not on file"; documents issued earlier get facts on first send or download, labelled "captured after issue".
9. **Seller address:** a new sender profile (append-only revisions, `entity:manage`) rather than extending `legal_entity_profile`.
10. **Quote validity** reuses the header due date; no accept or decline states; conversion is acceptance; the invoice made from a quote takes its due date from its own payment terms.
11. **Recurring:** drafts only (no auto-issue, no auto-send); creating a template keeps `policy:manage`.
12. **Numbering defaults:** `INV/`, `QT/`, `CN/`, continuous, strict, created by a person with `policy:manage` from the prompt; `PER_FISCAL_YEAR` is refused until numbering can carry the year; the 16-character GST rule is a warning, not a server rule.
13. **Budget size:** up to 100 income-statement accounts per budget in this phase (the wire's array cap); larger charts are refused with a clear reason.
14. **Report basis:** existing statements switch to accounting date and functional amounts (activity and current balance) on the canonical lane in S11 so all reports agree. This changes numbers for back-dated and foreign-currency entries; if the owner vetoes S11, budget-vs-actual still uses accounting date and functional amounts and the reports screen states the two bases.
15. **Gate exclusions:** `act_gate::excluded_reason` gains the dunning policy, sender profile and email preference prefixes and the dunning run. This is stricter only and needs no ADR amendment (ADR-0011 item 5 already forbids self-escalation); if the owner prefers the table alone, the rows stay `Exclude` or `NotForModel` without the gate change.
16. **Capabilities:** sending and reminders `invoice:issue`; the dunning run `invoice:issue` held by the worker principal's membership, and refused for any other principal; preferences `party:write`; sender profile and dunning policy `entity:manage`; budgets and cash classes `period:close`; exports `report:export`. No new capability token.
17. **Exports:** server-side CSV and PDF, capped at 10,000 rows.
18. **Mobile:** included as optional slice S16; may move to Phase 3 parity.
19. **Backlog on first SMTP deploy:** intents queued before pinned content existed are parked as "needs a decision" and never sent automatically; a person requeues each one they still want sent.

## Out of scope

See the closing list in `requirements.md`. In short: statement and scheduled report emails, bounce processing, per-workspace SMTP and DKIM, unsubscribe links, SMS and WhatsApp, Indic shaping and regional templates, per-fiscal-year numbering, entity selection for the existing statements in multi-entity tenants, e-invoice IRN and QR, digital signatures, debit notes, credit refunds, customer quote acceptance, recurring auto-issue and auto-send, AI tools for these operations, direct-method and consolidated cash flow, balance-sheet and dimensional budgets.
