# Outbound email, sales documents and reports (roadmap Phase 7, streams 1 to 3)

Scope: gaps F2 (outbound email for document delivery, payment reminders and dunning), F9 (quotes, credit notes, recurring invoices, PDF) and F5 (cash-flow statement, CSV/PDF export, GL budgets with budget-vs-actual) from [the roadmap](../../../docs/roadmap/2026-11-ai-run-suite.md) ("Phase 7: Complete the suite", items 1 to 3). Stream 4 onwards (payment runs, onboarding, workbenches, webhooks, payroll) is out of scope. Continues [usable-core](../usable-core/requirements.md) (invoice print, report CSV, period control) and [party-item-data](../party-item-data/requirements.md) (party record, merge aliases, item master).

Constraints that bind every requirement:

- Exact `Decimal` money over `NUMERIC(28,4)`, rendered only through `render::format_money` (`apps/core/src/render.rs:27`); money crosses the wire and lands in every rendered artifact (HTML, PDF, CSV, email) as that exact text, never a float.
- Every write goes through `uow::execute` (receipt and audit before any effect is visible), carries an idempotency key, and is tenant-isolated through `db::routing`.
- Issued documents, their snapshots, journals, open-item events, delivery attempts and every new history table are append-only. A correction is a new forward record (credit note, new revision, new notice), never an edit.
- Every AI-originated write passes the governed `act_gate` under the workspace policy (ADR-0011). No new command is offered to a model by this spec. Every email to an outside party traces to a decision a person made: either the person sends it (document send, manual reminder, resend), or a person activated a dunning policy whose schedule then sends reminders. The scheduled run is an internal worker operation: it is not mounted on any HTTP route, it is `NotForModel` in the reach table and excluded by `act_gate::excluded_reason`, so no AI origin (chat, `tools/invoke`, MCP or a triggered run) can start it, and no AI path can activate, edit or deactivate the policy that drives it.
- Prepare and export only: no filing partner, no live bank feed, no live payment release. Email leaves the system only through the deployment's configured SMTP relay.
- New tables and columns arrive only as new tenant-template migrations; the golden parity suite and `tests-container/tests/schema_diff.rs` stay green (new tables are appended to its extra-table list, `schema_diff.rs:132-150`).
- No financial `/api/v1` route is added. `GET /health` stays the only unauthenticated route.
- India first: GST-registered sellers, INR, the Indian fiscal year and Indian numbering limits are the default case; nothing is India-only in code unless stated.

## Glossary

- **Mail transport**: the deployment-wide SMTP relay configured by environment variables. One per deployment, shared by all workspaces.
- **Mail readiness**: `READY`, `NOT_CONFIGURED` or `INVALID` (with a reason), derived from the environment the same way `vault::readiness` is (`apps/core/src/finance/vault.rs:116-129`), computed once per process at startup.
- **Delivery intent**: one `delivery_intents` row (existing, migration `m20261002_000129_create_document_delivery.sql:164`): which frozen document snapshot goes to which pinned address for which purpose.
- **Send marker**: a durable record, written before the SMTP conversation starts, that one delivery attempt (job and attempt number) may have reached the relay. An attempt whose outcome was recorded (sent, retryable or permanent failure) resolves its marker; a marker with no recorded outcome means the outcome is unknown.
- **Pinned message parts**: the subject, plain-text cover, HTML cover and PDF attachment rendered and stored for an intent before its job is queued.
- **Presentation facts**: the seller and buyer names, addresses, tax identities, place of supply and per-line HSN/SAC in force when a document was issued, frozen once, beside (not inside) the digest-verified issue snapshot. Facts that were not on file at issue are recorded as missing.
- **Sender profile**: the workspace's own business name for documents, postal address, phone, reply-to email and footer note, kept as append-only revisions.
- **Email preference**: a party's opt-out state for `REMINDERS` or `ALL` email, kept as append-only events. An opt-out recorded on any member of a party family blocks the whole family until an opt-in for the same scope is recorded on the family's surviving party after it. A merge records no event, so it never clears an opt-out.
- **Dunning policy**: the workspace's reminder schedule (stages relative to the due date), kept as append-only revisions, inactive until a person activates it.
- **Dunning notice**: one record that a stage was sent (or skipped, with the reason) for one open item.
- **Party family**: a party plus every party merged into it (`party_family`, `m20261119_000160_party_merge_and_duplicate_keys.sql:62-70`); its surviving party is `resolve_party` of any member (same file, line 48).
- **Cash class**: `CASH`, `OPERATING`, `INVESTING` or `FINANCING`, the cash-flow section a balance-sheet account reports under.
- **GL budget**: a named plan of amounts per income-statement account per fiscal period of one fiscal year and book, kept as append-only revisions.

## 1. Outbound email transport (F2)

1.1 WHEN the `core` API process or the `core-worker` starts THEN each SHALL compute mail readiness once from `SMTP_HOST`, `SMTP_PORT`, `SMTP_SECURITY`, `SMTP_USERNAME`, `SMTP_PASSWORD` (or `SMTP_PASSWORD_FILE`) and `MAIL_FROM_ADDRESS` (optional `MAIL_FROM_NAME`) and install it as the process's mail gate. Readiness SHALL be `NOT_CONFIGURED` when `SMTP_HOST` or `MAIL_FROM_ADDRESS` is unset or blank, `INVALID` with a reason when any value is malformed or the security mode is unsafe, and `READY` otherwise. A process that never installed a gate SHALL behave as `NOT_CONFIGURED`. The password SHALL never be logged, echoed, stored in a receipt or returned by any read.

1.2 WHEN mail readiness is not `READY` THEN every command that would send email (`document_delivery.dispatch`, `document_delivery.requeue`, `document_delivery.resend_after_unknown`, `receivables.reminder.send`, and the dunning run) SHALL be refused with `FEATURE_UNAVAILABLE` and reason `email_not_configured` or `email_config_invalid:<reason>`, and SHALL create no delivery intent, no rendered artifact and no job. (Fail closed.)

1.3 WHEN the capabilities report is read THEN each send command SHALL show `available: false` with the same reason whenever mail readiness is not `READY`, following the existing reason precedence (internal, capability, scope, then configuration), as the bank-detail vault does in `api/v2/meta.rs:29-48`.

1.4 WHEN `SMTP_SECURITY` is `starttls` or `tls` THEN the transport SHALL require a valid TLS session (certificate verified) before authenticating. A plaintext mode (`none`) SHALL be accepted only when `SMTP_HOST` is a loopback address or `localhost`, or when it is a single-label host name (a container service name such as `mailpit`, no dot) and neither `SMTP_USERNAME` nor a password is set. Any other plaintext configuration SHALL make readiness `INVALID` (`plaintext_remote_host` or `plaintext_with_credentials`). No other flag (including `CORE_DEV_AUTH`) SHALL widen this rule.

1.5 WHEN a message is composed THEN the `From` address SHALL be `MAIL_FROM_ADDRESS`, the display name SHALL be the sender profile's business name (falling back to `MAIL_FROM_NAME`, then the entity legal name), `Reply-To` SHALL be the sender profile's reply-to address when one is set, and no header value SHALL contain a carriage return, line feed or other control character taken from data. The `Message-ID` SHALL be derived deterministically from the intent's provider key and enqueue generation.

1.6 WHEN the relay answers THEN the outcome SHALL be classified: a 2xx acceptance is `SENT`; a 4xx reply, a connection failure or a TLS handshake timeout is retryable (backoff, then dead-letter after the attempt budget); a 5xx reply or an authentication failure is permanent (dead-letter and a work item). Every attempt SHALL be recorded in `delivery_attempts` with the reply code and a reason that never contains credentials. A retryable failure SHALL lead to a further send attempt, never to `send_outcome_unknown`.

1.7 WHEN a worker crashes or loses its lease after a send attempt may have started and before that attempt's outcome was recorded THEN the next claim of that job SHALL NOT send again; it SHALL park the intent as dead with reason `send_outcome_unknown` and raise a work item. A person MAY then resend it, and that resend SHALL require an explicit acknowledgement that the recipient may receive the email twice. (At most once per attempt whose outcome is unknown; recorded failures retry as 1.6 says.)

1.8 WHEN mail readiness is `READY` in the worker and pinned message parts exist (section 2.8) THEN the standard worker host (`finance/jobs/compose.rs:407-430`) SHALL bind a delivery lane that drains `document_delivery.deliver` jobs through the SMTP adapter. WHEN readiness is not `READY` THEN no delivery lane SHALL be bound, queued jobs SHALL stay pending untouched, and the worker SHALL report the reason in its startup log and heartbeat detail. The lane SHALL NOT be bound in any release that lacks pinned message parts.

1.9 WHEN tests or CI run THEN no real recipient SHALL be emailed: unit and default-suite tests SHALL use the existing `RecordedSink` (`integrations/document_delivery/adapter.rs:73-156`), and the container suite SHALL send through a local SMTP capture container only.

1.10 WHEN the SMTP adapter is about to send an intent THEN the worker SHALL re-check, in the prepare transaction: (a) the intent has pinned message parts, otherwise the intent is parked dead with `content_not_pinned` and a work item (an intent queued before this spec is never sent with its old body); (b) the party family is not opted out of `ALL` email, and for a reminder not opted out of `REMINDERS`; (c) for a reminder, the open item is still `OPEN` with a positive open amount and not disputed. A failed (b) or (c) SHALL cancel the intent (`CANCELLED`, no work item) with the reason recorded and shown in delivery history.

## 2. Document rendering, PDF and the send action (F2, F9)

2.1 WHEN a person with `entity:manage` saves the sender profile (business name for documents, postal address lines, state, postal code, country, phone, reply-to email, footer note) THEN a new revision SHALL be appended and earlier revisions SHALL stay readable. The reply-to address SHALL pass the same syntax check as recipient addresses.

2.2 WHEN a receivable-side document (invoice, quote, credit note) is issued THEN, in the same transaction as the issue, the system SHALL record its presentation facts exactly once: seller (sender profile revision in force, legal name, GSTIN from the active registration), buyer (party display name, billing address, primary tax identity, derived state), place of supply, and per-line HSN/SAC and tax category from the catalog item. The issue snapshot and its digest SHALL be unchanged. Missing inputs (no sender profile, no buyer address, no GST registration, no HSN/SAC) SHALL NOT block the issue: the facts SHALL record each missing field by name, the PDF SHALL say "not on file" for it, and the only correction SHALL be forward (void and reissue, or a credit note). Before issuing, the screen SHALL warn which facts are missing.

2.3 WHEN a document issued before 2.2 shipped is first rendered THEN its presentation facts SHALL be captured once at that moment, marked `CAPTURED_AFTER_ISSUE` with the capture time, and shown as such on any screen that inspects them. Later edits to the party, item or sender profile SHALL change neither the facts nor any later rendering.

2.4 WHEN a person downloads a PDF of an issued document, or a document email is composed THEN the PDF SHALL be rendered server-side from the issue snapshot plus its presentation facts, with no live master-data read, and the same inputs and template version SHALL produce byte-identical output. Every money figure in the PDF SHALL be the snapshot's exact string. Seller and buyer appear by name and address, never by identifier.

2.5 WHEN the seller holds a GSTIN in its presentation facts THEN an invoice PDF SHALL be titled "Tax invoice" and SHALL show both GSTINs, place of supply, per-line HSN/SAC and the tax components by name and amount; otherwise it SHALL be titled "Invoice". A quote SHALL be titled "Quotation" and show its validity date; a credit note SHALL be titled "Credit note" and name the original invoice number when it references one, or the stated reason when it does not.

2.6 WHEN any text to be placed in a PDF contains a character the embedded font cannot draw THEN rendering SHALL fail with `unsupported_glyphs` (naming the code points) and no partial PDF SHALL be produced. A document send SHALL then be refused and the screen SHALL offer the browser print view. A reminder (manual or scheduled) SHALL instead be sent without the attachment, its notice recording `attachment_omitted:unsupported_glyphs`, because the email text itself carries any script.

2.7 WHEN a person opens an issued invoice, quote or credit note THEN they SHALL be able to send it by email: choose one of the party's email contact channels (primary preselected), see the subject, cover text and attachment name before sending, and confirm. The send SHALL go through `document_delivery.dispatch`; a second click on the same version SHALL not send twice (the dispatch dedupe key already covers this, `integrations/document_delivery/intents.rs:240-246`, `digest.rs:56`). An explicit "send again" SHALL use a new purpose and say so.

2.8 WHEN an email is sent for a document THEN it SHALL carry a short cover text (plain text and HTML) and the document PDF as an attachment, both pinned to the intent before the job is queued, so a retry sends the same bytes. The attached PDF SHALL be stored entity-scoped and registered as an evidence object, as rendered artifacts are today (`m20261002_000129_create_document_delivery.sql:144`).

2.9 WHEN a person views a document THEN its delivery history SHALL list each intent with recipient, purpose, state (`Queued`, `Sent`, `Failed`, `Needs a decision`, `Not sent` with the cancellation reason), attempts, the last failure reason in words and the time, and SHALL offer requeue for a dead intent (with the 1.7 acknowledgement when the outcome is unknown). State SHALL never be conveyed by colour alone.

2.10 WHEN mail readiness is not `READY` THEN the send action SHALL be shown disabled with the reason and where it is configured, and print or PDF download SHALL remain available. The copy "Issuing does not email the customer" (`apps/web/src/features/money-in/InvoiceIssuedPage.tsx:164`) SHALL be replaced by text that is true for the workspace's configuration.

2.11 WHEN any customer-facing HTML is produced (document cover, reminder) THEN every data-derived string (names, addresses, memo, footer note, document number, amounts) SHALL be HTML-escaped, and the plain-text part SHALL carry the same strings unescaped.

## 3. Email opt-out and manual reminders (F2)

3.1 WHEN a person with `party:write` records that a customer has asked not to receive email THEN an opt-out event SHALL be appended for scope `REMINDERS` or `ALL`, with a reason, on the family's surviving party. Reversing it (opt back in) SHALL be a new event recorded by a person on the surviving party, never an edit or delete.

3.2 WHEN a party family is blocked for `ALL` (glossary) THEN `document_delivery.dispatch`, `document_delivery.requeue` and `document_delivery.resend_after_unknown` for that party SHALL be refused (`FORBIDDEN`, reason `recipient_opted_out`), the send dialog SHALL say why, and an intent already queued SHALL be cancelled at send time (1.10). WHEN it is blocked only for `REMINDERS` THEN document sends SHALL proceed and reminders SHALL be refused, skipped or cancelled.

3.3 WHEN two parties are merged THEN an opt-out on either SHALL keep blocking the family (the merge records no event); only an opt-in recorded on the surviving party after that opt-out SHALL clear it. The party record SHALL show an inherited opt-out with the name of the merged party it came from and offer the opt-in on the survivor.

3.4 Every email SHALL end with a footer that says how to stop reminders (reply to the sender) and names the sending business. No public unsubscribe link or unauthenticated route SHALL be added in this phase.

3.5 WHEN a person with `invoice:issue` sends a payment reminder for one open receivable THEN `receivables.reminder.send` SHALL take the reminder date from the entity's local date in its accounting timezone (no caller-supplied date), check the item is open with a positive open amount, not disputed, and its party family not opted out; SHALL pin the open amount and due date as of the command into the reminder text; SHALL attach the invoice PDF when it can be rendered (2.6); and SHALL record a manual dunning notice. A second reminder for the same item on the same local date SHALL return the first one.

## 4. Dunning schedule (F2)

4.1 WHEN a person with `entity:manage` saves a dunning policy THEN a new revision SHALL be appended with: up to six stages, each an offset in days relative to the due date (negative for before due), a message tone (`FRIENDLY`, `FIRM`, `FINAL`), a minimum open amount (exact decimal, non-negative) and the local send hour. A policy SHALL start inactive; activating and deactivating are separate audited commands by a person.

4.2 WHEN no policy is active THEN no automatic reminder SHALL be sent.

4.3 WHEN the daily dunning run evaluates an open receivable THEN it SHALL select at most one stage: the highest stage whose send date (due date plus offset) is on or before the run's accounting date and that has not already been sent or skipped for that item.

4.4 WHEN an item is not `OPEN`, has an open amount at or below the minimum, is disputed, carries a promised date on or after the run date, belongs to an opted-out party family, or its party has no usable email channel THEN no email SHALL be sent for it, and a `SKIPPED` notice SHALL be recorded with the reason only when a stage was otherwise due. WHEN preparing one item's reminder fails for a domain reason (an unsafe header value, an invalid stored address, a render error other than 2.6) THEN that item alone SHALL be recorded `SKIPPED` with `send_failed:<reason>` and a work item, and the other items in the run SHALL proceed.

4.5 WHEN the run finds several stages due for one item (for example after the worker was down) THEN it SHALL send only the latest due stage and record the earlier unsent stages as `SKIPPED` (`superseded`), so a customer never receives a burst.

4.6 WHEN the run executes for an entity and accounting date THEN it SHALL run as a sequence of pages, each one command through `uow::execute` as the worker principal, with idempotency key `worker:dunning:<entity>:<date>:<page>`, each handling at most 100 items that are due and have no notice for their selected stage, in open-item id order. The notices written by earlier pages SHALL be the cursor (no client-supplied cursor), so a replay of a page returns its original receipt and sends nothing new, and pages stop when one finds no eligible items. It SHALL start after the policy's send hour in the entity's accounting timezone (`legal_entity_profile.accounting_timezone`). Each (open item, stage) SHALL have at most one notice ever. The run SHALL be an internal operation: not mounted on any route, refused for any principal other than the configured worker principal, and listed in the capabilities report as `internal_worker_operation`.

4.7 WHEN a person opens an invoice, a customer record or the reminders settings THEN they SHALL see the notices sent and skipped, with stage, date, pinned amount, recipient and delivery state.

## 5. Numbering and quotes (F9)

5.1 WHEN a person issues an invoice, quote or credit note and no active numbering series exists for that kind (today issue fails with `no_active_series:<kind>`, `commercial/documents/rows.rs:103-129`, and nothing seeds a series) THEN the app SHALL offer a person holding `policy:manage` a default series (`INV/`, `QT/`, `CN/`; continuous; strict) to review and create through `commercial.document_series.upsert`; anyone else SHALL see who can set it up.

5.2 WHEN a series is created or changed THEN `commercial.document_series.upsert` and the issue path SHALL refuse `PER_FISCAL_YEAR` numbering (`FORBIDDEN`, `numbering_scope_unsupported`), because the issued number does not contain the fiscal year and the year key does not fit its column (design, review resolution 2). WHEN the workspace country is India THEN the series form SHALL warn when prefix length plus seven digits would exceed 16 characters (GST invoice rule; the number is prefix plus unpadded sequence, `documents/rows.rs:789-791`), and SHALL accept only letters, digits, `/` and `-` in the prefix.

5.3 WHEN a person creates a quote THEN it SHALL use the same line editor, item picker and totals preview as invoices, with "Valid until" stored in the header's due date. A draft quote SHALL be editable and discardable; issuing gives it a number and an immutable snapshot and posts nothing (`DocumentKind::posts`, `documents/types.rs:78-82`).

5.4 WHEN quotes are listed THEN each SHALL show a derived status, exactly one of: `Draft`, `Open`, `Expired` (valid-until date passed and not converted), `Converted` (a conversion row exists), `Void`; plus whether it was emailed.

5.5 WHEN a person converts an issued quote THEN the app SHALL call `receivables.quote.convert` (`receivables/conversions.rs:34`), open the resulting invoice draft, and show the link both ways. The invoice draft SHALL NOT inherit the quote's valid-until date as its due date: its due date and any early-settlement discount SHALL come from its payment terms at issue unless a person sets a due date on the draft. Converting the same quote again SHALL return the same invoice draft.

5.6 WHEN a person voids an issued quote THEN it SHALL go through `commercial.document.void` with a required reason; a converted quote SHALL not be voidable from the quote screen (the invoice is the live document).

## 6. Credit notes (F9)

6.1 WHEN credit notes are listed THEN each SHALL show number, customer, original invoice (or "Independent" with its reason), amount, date, how much of its credit is still unapplied, and whether it was emailed.

6.2 WHEN a person credits part of an invoice THEN they SHALL pick lines and quantities (each line referencing the original line through `source_line_ref`), see the computed credit before issuing, and the system SHALL refuse (`FORBIDDEN`, `credit_exceeds_original:<remaining>`) any credit note whose gross, added to the gross of the original's earlier issued and non-void credit notes, would exceed the original's gross, or whose quantity on a referenced line would exceed that line's remaining quantity.

6.3 WHEN a person issues an independent credit note (no original) THEN a reason SHALL be required (as the server already requires, `documents/corrections.rs:208`) and the party, currency and lines SHALL be entered as for an invoice.

6.4 WHEN a credit note has unapplied credit THEN a person SHALL be able to apply it to one or more of the same customer's open invoices through `corrections.credit.apply` (`settlements/corrections/types.rs:47`), with amounts that cannot exceed either the credit's remaining amount or each invoice's open amount, and the screen SHALL show the result.

6.5 WHEN a credit note is issued THEN it SHALL be printable, downloadable as PDF and sendable exactly as an invoice (section 2).

6.6 Refunding unapplied credit as cash is out of scope (it belongs to the payments stream); the screen SHALL say that the remaining credit stays on the customer's account.

## 7. Recurring invoices (F9)

7.1 WHEN a person opens recurring invoices THEN the app SHALL list the workspace's recurring templates (customer, frequency, next period, lifecycle, amount of the current version, generated count) through a new paged read, and each template's occurrences with their state and a link to the generated draft.

7.2 WHEN a person with `policy:manage` creates a recurring invoice THEN the app SHALL call `projects.recurring.create` with generation mode `DRAFT`, a customer picked by name, frequency, start and optional end or cycle count, renewal kind, and lines entered with the invoice line editor. Changing amounts later SHALL add a version effective from a chosen period (`projects.recurring.add_version`), never edit a past occurrence.

7.3 WHEN an occurrence generates its draft THEN each template line's item, tax code, account, unit of measure and discount SHALL carry onto the draft line. Template versions stored before this change (lines without those keys) SHALL generate exactly as they do today (`projects/recurring.rs:1046-1100`).

7.4 WHEN a person suspends, resumes or cancels a template THEN the app SHALL use `projects.recurring.transition` and `projects.recurring.cancel` with a confirmation that states what stops and from which period.

7.5 Generated drafts SHALL appear in the invoice drafts list marked as recurring, and SHALL be issued and sent by a person. Automatic issue and automatic sending are out of scope.

## 8. Report date basis (F5 prerequisite)

8.1 WHEN the trial balance, income statement or balance sheet is read for a canonical-lane workspace THEN period bounds SHALL apply to each journal line's `accounting_date` (today they apply to `posted_at`, `apps/core/src/accounting/service.rs:440-462`), and every amount in the response, including the per-account `current_balance` column (`accounting/canonical.rs:90-98`), SHALL be the functional amount, so every figure in one report and in budget-vs-actual uses one basis. The legacy lane SHALL be unchanged.

8.2 WHEN this change ships THEN the reports screen SHALL state the basis ("by accounting date, in the functional currency"), and the change SHALL be called out in the pull request as a behaviour change for back-dated entries and for foreign-currency lines.

## 9. Cash-flow statement (F5)

9.1 WHEN a person opens the cash-flow statement for a period THEN it SHALL be produced by the indirect method from the primary book of the entity in the caller's binding: net profit for the period, then operating adjustments and working-capital changes, investing and financing sections, net change in cash, cash at the start and cash at the end, each line by account name with exact amounts.

9.2 For any period, cash at the start plus the net change SHALL equal cash at the end exactly, and the net change SHALL equal the sum of the three sections exactly.

9.3 WHEN an account has no explicit cash class THEN its class SHALL default, in order: the ledger account of an active bank account (`bank_accounts.ledger_account_id`) is `CASH`; a fixed-asset cost account (`fa_assets.asset_account`) is `INVESTING`; an accumulated-depreciation account (`fa_assets.acc_dep_account`) is `OPERATING`; any other equity account is `FINANCING`; any other asset or liability account is `OPERATING`. The statement SHALL list which accounts used a default.

9.4 WHEN a person with `period:close` sets an account's cash class THEN a new classification event SHALL be appended (effective for every later read; history kept), through a command with an idempotency key and audit.

## 10. Report export (F5)

10.1 WHEN a person exports any report (income statement, balance sheet, trial balance, cash flow, AR and AP aging, customer and vendor statements, control tie-out, budget-vs-actual) as CSV THEN the server SHALL produce the full result for the chosen range (not only the rows on screen), with the same column labels and exact cell strings the screen shows, every field quoted, and formula-leading text defused exactly as `apps/web/src/features/reports/csv.ts` does today. The file SHALL be a UTF-8 byte-order mark followed by exactly what `tableToCsv` (`csv.ts:24-28`) produces for the same table, matching today's download (`csv.ts:54-58`).

10.2 WHEN a person exports a report as PDF THEN the server SHALL render it with the same PDF module as documents, showing the workspace name, report title, period or as-at date, basis and generation time, and the same rows and exact strings; same rows and inputs SHALL give byte-identical PDFs except the generation time line, which SHALL be a parameter of the render.

10.3 WHEN an export would exceed 10,000 rows THEN it SHALL be refused with `export_too_large` and the screen SHALL suggest a shorter period.

10.4 Exports SHALL require `report:export`, show exactly what the same report shows on screen for the same caller, and never include identifiers a person did not see on screen except where a column is labelled as one.

## 11. GL budgets and budget-vs-actual (F5)

11.1 WHEN a person with `period:close` creates a budget THEN it SHALL name a fiscal year of the primary book of the entity in the caller's binding and hold, per income-statement account and per fiscal period of that year, an exact amount in the functional currency in the account's natural sign (revenue as income, expense as spend). Amounts SHALL travel as decimal text with at most four fractional digits.

11.2 WHEN a budget is changed THEN a new revision SHALL be appended with the full set of lines and the revision the editor saw (stale revisions refused); earlier revisions SHALL stay readable and comparable. Budgets move `DRAFT` to `ACTIVE` to `RETIRED` by audited commands; a retired budget stays readable.

11.3 WHEN a person reads budget-vs-actual for a budget revision and a range of its periods THEN actuals SHALL be read from the budget's own entity and `book_id` (never another entity's book), and each account and period SHALL show budget, actual (activity on the 8.1 basis), variance (actual minus budget, exact) and variance percent (variance divided by budget, rounded half-even to two places; empty when the budget is zero), with totals for revenue, expense and net, and whether each variance is favourable stated in words.

11.4 WHEN a person starts a budget THEN they SHALL be able to prefill it from the prior fiscal year's actuals per account and period, optionally uplifted by an exact percentage (rounded half-even to four places), or import it from CSV (account number and one column per period) with a preview that classifies every row before anything is saved.

11.5 Budgets for balance-sheet accounts, by dimension or cost centre, and multi-currency budgets are out of scope.

## 12. Authorization, audit and AI reach

12.1 Every new person-facing command SHALL be registered in the hand-written v2 surface (`api/v2/suite/mod.rs:22-30` and its router), have an authority row in `finance/commands/authority.rs` (kept sorted; the table is binary-searched), pass through `uow::execute`, and appear in the capabilities report. The dunning run SHALL have an authority row (`invoice:issue`) and appear in the report as internal, but SHALL NOT be mounted on a route.

12.2 Every new command SHALL have exactly one row in `finance/copilot/reach/decisions.rs` (sorted) and the regenerated `reach/catalog.txt`: person-initiated sends and resends (`receivables.reminder.send`, `document_delivery.resend_after_unknown`) and freezing presentation facts (`commercial.document.capture_presentation`) `Always`; dunning policy save, activate and deactivate, sender profile save, and email preference changes `Exclude` (a model never sets up its own outbound mail, its sender identity or a customer's consent); budget and cash-class writes `Always`; the dunning run `NotForModel` and caught by `act_gate::excluded_reason`. No new command is `Offer`.

12.3 Every new read SHALL check its capability, resolve the entity from the caller's binding, page with a real cursor where it lists, and return money as text.

12.4 Every new screen SHALL follow the shared design specification (`/Users/jai/.agents/DESIGN.md`) with `@finops/ui/primitives`: one primary action per view, all states (loading, empty, error, no access), keyboard path, tabular numerals for money, status in words with an icon, never colour alone, and the spec's token check returning nothing; screenshots at 375px and 1280px in light and dark.

## 13. Mobile (optional, may move to Phase 3 parity)

13.1 WHEN a person opens an issued invoice on mobile THEN they SHALL be able to send it (same rules as 2.7 and 2.10) and share its PDF.

13.2 WHEN a person opens reports on mobile THEN the cash-flow statement and budget-vs-actual SHALL be readable.

## Out of scope (deferred, with reason)

- Customer statement emails, scheduled report emails: not in the roadmap line for this stream; the transport makes them small later.
- Bounce, complaint and delivery-status-notification processing: needs an inbound path; `GET /health` must stay the only unauthenticated route and email-in is gated in ai-operator 2c-9.
- Per-workspace SMTP credentials, custom sending domains and DKIM signing per workspace: needs secret storage and domain verification per tenant; the deployment relay covers the first release.
- A public one-click unsubscribe link: needs an unauthenticated route (owner decision 4).
- SMS and WhatsApp reminders: a second channel; the delivery channel enum (`document_delivery/types.rs:57-75`) is ready for it later.
- Indic-script shaping in PDFs and Hindi or regional templates: needs a shaping-capable renderer and fonts; fail-closed rule 2.6 protects correctness meanwhile, and reminders still go out without the attachment.
- Per-fiscal-year numbering (for example `INV/2026-27/1`): the issued number today is prefix plus sequence only and the year key column is `VARCHAR(15)` while the key written is a 36-character fiscal-year id (`commercial/documents/issue.rs:187-203`, `m20261002_000125_create_commercial_documents_v2.sql:291, 321`). Fixing it needs a numbering-format decision and a new column, so this phase refuses the mode (5.2) instead of shipping a broken one.
- Entity selection for the existing trial balance, income statement and balance sheet in tenants with more than one entity: they pick the first entity (`accounting/canonical.rs:67-85`), a pre-existing limitation; new reads here (cash flow, budget-vs-actual) resolve from the binding.
- E-invoice IRN and signed QR, e-way bills, digital signatures on PDFs: roadmap Phase 5d.
- Debit notes and supplier-side documents: payables side, not "sales documents".
- Cash refund of unapplied credit: payments stream (Phase 7 item 4).
- Quote acceptance by the customer (portal, e-sign): needs an external surface.
- Recurring auto-issue and auto-send: changes what happens without a person on a customer-binding document; a later decision.
- AI tools for these operations: the Phase 2b generator will classify them; every new row here is `Always`, `Exclude` or `NotForModel`.
- Direct-method cash flow, consolidated cash flow, balance-sheet and dimensional budgets.
