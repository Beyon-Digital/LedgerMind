# Outbound email, sales documents and reports (roadmap Phase 7, streams 1 to 3)

Scope: gaps F2 (outbound email for document delivery, payment reminders and dunning), F9 (quotes, credit notes, recurring invoices, PDF) and F5 (cash-flow statement, CSV/PDF export, GL budgets with budget-vs-actual) from [the roadmap](../../../docs/roadmap/2026-11-ai-run-suite.md) ("Phase 7: Complete the suite", items 1 to 3). Stream 4 onwards (payment runs, onboarding, workbenches, webhooks, payroll) is out of scope. Continues [usable-core](../usable-core/requirements.md) (invoice print, report CSV, period control) and [party-item-data](../party-item-data/requirements.md) (party record, merge aliases, item master).

Refreshed on 25 December 2026: outbound email goes through the HTTP mail gateway, not SMTP; an email carries a link, not an attachment; customer documents print two decimals (ADR-0019). Sections 1 and 2 were rewritten, 3 amended and 14 added. `design.md` records what became of each default decision.

Constraints that bind every requirement:

- Exact `Decimal` money over `NUMERIC(28,4)`, rendered only through `render::format_money` (`apps/core/src/render.rs:27`); money crosses the wire and lands in every export as that exact text, never a float. What a customer reads (PDF, customer page, email) prints two decimals through `render::format_money_printed`, as ADR-0019 defines.
- Every write goes through `uow::execute` (receipt and audit before any effect is visible), carries an idempotency key, and is tenant-isolated through `db::routing`.
- Issued documents, their snapshots, journals, open-item events, delivery attempts and every new history table are append-only. A correction is a new forward record (credit note, new revision, new notice), never an edit.
- Every AI-originated write passes the governed `act_gate` under the workspace policy (ADR-0011). No new command is offered to a model by this spec. Every email to an outside party traces to a decision a person made: either the person sends it (document send, manual reminder, resend), or a person activated a dunning policy whose schedule then sends reminders. The scheduled run is an internal worker operation: it is not mounted on any HTTP route, it is `NotForModel` in the reach table and excluded by `act_gate::excluded_reason`, so no AI origin (chat, `tools/invoke`, MCP or a triggered run) can start it, and no AI path can activate, edit or deactivate the policy that drives it.
- Prepare and export only: no filing partner, no live bank feed, no live payment release. Email leaves the system only through the deployment's mail gateway.
- New tables and columns arrive only as new tenant-template migrations; the golden parity suite and `tests-container/tests/schema_diff.rs` stay green (new tables are appended to its extra-table list, `schema_diff.rs:132-150`).
- No financial `/api/v1` route is added. The only new unauthenticated routes are the three for one linked document (section 14); every other route keeps its authentication.
- India first: GST-registered sellers, INR, the Indian fiscal year and Indian numbering limits are the default case; nothing is India-only in code unless stated.

## Glossary

- **Mail gateway**: the HTTP service that sends and receives mail for the app (`finance/integrations/mail_gateway.rs`). The app holds no mailbox login. One per deployment, set in admin Settings (`mail_gateway`) or with `MAIL_GATEWAY_URL` and `MAIL_GATEWAY_TOKEN`, read on every call.
- **Document link**: a signed address for one issued document or statement that a customer opens without signing in. It expires and can be revoked. Only a hash of its token is stored.
- **Delivery intent**: one `delivery_intents` row (existing, migration `m20261002_000129_create_document_delivery.sql:164`): which frozen document snapshot goes to which pinned address for which purpose.
- **Pinned message**: the subject and HTML body stored for an intent before its job is queued. The link's address is not in it: the body holds a placeholder that the worker fills in as it sends.
- **Presentation facts**: the seller and buyer names, addresses, tax identities, place of supply and per-line HSN/SAC in force when a document was issued, frozen once, beside (not inside) the digest-verified issue snapshot. Facts that were not on file at issue are recorded as missing.
- **Sender profile**: the workspace's own business name, address, tax id, logo, bank details to print, UPI id, reply-to email, phone and footer note, kept as append-only revisions.
- **Statement snapshot**: a customer statement for a period, frozen when a person prepares it, so its PDF and its link never change.
- **Email preference**: a party's opt-out state for `REMINDERS` or `ALL` email, kept as append-only events. An opt-out recorded on any member of a party family blocks the whole family until an opt-in for the same scope is recorded on the family's surviving party after it. A merge records no event, so it never clears an opt-out.
- **Dunning policy**: the workspace's reminder schedule (stages relative to the due date), kept as append-only revisions, inactive until a person activates it.
- **Dunning notice**: one record that a stage was sent (or skipped, with the reason) for one open item.
- **Party family**: a party plus every party merged into it (`party_family`, `m20261119_000160_party_merge_and_duplicate_keys.sql:62-70`); its surviving party is `resolve_party` of any member (same file, line 48).
- **Cash class**: `CASH`, `OPERATING`, `INVESTING` or `FINANCING`, the cash-flow section a balance-sheet account reports under.
- **GL budget**: a named plan of amounts per income-statement account per fiscal period of one fiscal year and book, kept as append-only revisions.

## 1. Outbound email through the mail gateway (F2)

1.1 The app SHALL send mail only through the mail gateway. The gateway takes `{key, to, subject, text|html}` and has no field for an attachment, a sender name or a reply address, so an email SHALL carry a link to the document, and SHALL name the business and its reply address in the body.

1.2 WHEN the gateway, `PUBLIC_APP_URL` or `DOCUMENT_LINK_SECRET` is not configured THEN a command that sends email SHALL be refused with `FEATURE_UNAVAILABLE` and `email_not_configured`, `public_url_not_configured` or `document_links_not_configured`, and SHALL create no intent, link or job. An intent already queued SHALL wait while the gateway is unset, as it does today.

1.3 WHEN the gateway answers THEN a 2xx is sent; 408, 429, 401, 403, 5xx and a connection failure are retryable; any other 4xx is permanent. (Exists: `mail_gateway.rs::post_mail`.)

1.4 WHEN a worker crashes after a send and before its outcome is recorded THEN the retry SHALL use the same `key` and the same bytes, so the gateway answers `duplicate` and the customer receives one email. (Exists: `provider_message_key`; the pinned message keeps the bytes the same.)

1.5 WHEN the worker is about to send through the gateway THEN it SHALL re-check in the prepare transaction: (a) the intent has a pinned message, otherwise it is parked dead with `content_not_pinned`, so the internal HTML artifact never reaches a customer; (b) the party family is not opted out of `ALL` email, nor of `REMINDERS` for a reminder; (c) for a reminder, the open item is still open, positive and undisputed. A failed (b) or (c) SHALL cancel the intent with the reason in the delivery history and no work item. A voided document SHALL never be sent.

1.6 WHEN tests or CI run THEN no real recipient SHALL be emailed: tests use `RecordedSink` or a gateway stub on the loopback address.

## 2. Sender profile, documents and the send action (F2, F9)

2.1 WHEN a person with `entity:manage` saves the sender profile THEN a new revision SHALL be appended and earlier revisions SHALL stay readable. It holds the business name (required), up to four address lines, city, state, postal code, country, phone, a tax id with its label, a logo (PNG or JPEG, at most 40 KB), bank details to print (account name, number, bank, branch, IFSC or other routing code), a UPI id, a reply-to email and a footer note. The reply-to address SHALL pass the recipient syntax check and the UPI id SHALL be `name@handle`. A save based on an older revision SHALL be refused.

2.2 WHEN a receivable-side document (invoice, quote, credit note) is issued THEN, in the same transaction, the system SHALL record its presentation facts exactly once: the sender profile in force, the seller's legal name and tax registration number, the buyer's name, billing address and tax id, place of supply, per-line HSN or SAC and, for a credit note, the original's number and date. The issue snapshot and its digest SHALL be unchanged. Missing inputs SHALL NOT block the issue: the facts SHALL list each missing field by name.

2.3 WHEN a document issued before 2.2 is first shown, linked or sent THEN its facts SHALL be captured once at that moment and marked `CAPTURED_AFTER_ISSUE`. Later edits to the party, item or sender profile SHALL change neither the facts nor any later rendering.

2.4 WHEN a PDF is rendered THEN it SHALL be built from the issue snapshot and the presentation facts only, with no live master-data read, and the same inputs SHALL give identical bytes. Amounts SHALL follow ADR-0019. No internal identifier SHALL appear.

2.5 WHEN the document carries GST THEN an invoice SHALL be titled "Tax invoice" and SHALL show both GSTINs, place of supply, HSN or SAC per line, a tax summary by HSN or SAC and rate, and a statement when tax is payable on reverse charge; otherwise it SHALL be titled "Invoice". A quote SHALL be titled "Quotation" with its validity date. A credit note SHALL name the original invoice and its date, or the stated reason.

2.6 WHEN a document's text contains a character the embedded font cannot draw THEN the PDF SHALL be refused with `unsupported_glyphs` naming the code points, and no partial PDF SHALL be produced. The customer page and the email SHALL still work, because they carry any script.

2.7 WHEN a person prepares a customer statement for a period THEN its lines and balances SHALL be frozen as a statement snapshot with the same presentation facts, and its PDF SHALL be rendered from that snapshot.

2.8 WHEN a person with `invoice:issue` sends an issued document THEN `document_delivery.dispatch` SHALL create a link, pin the message and queue the delivery in one transaction. Sending the same version twice SHALL NOT send twice; an explicit "send again" SHALL use a new purpose.

2.9 WHEN a person views a document THEN its delivery history SHALL list each intent with recipient, purpose, state, attempts, last failure and time, the link's expiry, and how often the customer opened it.

2.10 WHEN any HTML for a customer is produced THEN every data-derived string SHALL be HTML-escaped.

## 3. Email preferences, unsubscribe and manual reminders (F2)

3.1 WHEN a person with `party:write` records that a customer has asked not to receive email THEN an opt-out event SHALL be appended for scope `REMINDERS` or `ALL`, with a reason, on the family's surviving party. Reversing it (opt back in) SHALL be a new event recorded by a person on the surviving party, never an edit or delete.

3.2 WHEN a party family is blocked for `ALL` (glossary) THEN `document_delivery.dispatch` and `document_delivery.requeue` for that party SHALL be refused (`FORBIDDEN`, reason `recipient_opted_out`), the send dialog SHALL say why, and an intent already queued SHALL be cancelled at send time (1.5). WHEN it is blocked only for `REMINDERS` THEN document sends SHALL proceed and reminders SHALL be refused, skipped or cancelled.

3.3 WHEN two parties are merged THEN an opt-out on either SHALL keep blocking the family (the merge records no event); only an opt-in recorded on the surviving party after that opt-out SHALL clear it. The party record SHALL show an inherited opt-out with the name of the merged party it came from and offer the opt-in on the survivor.

3.4 Every reminder SHALL carry a link to stop reminders, and every email SHALL name the sending business and how to reply. Stopping reminders SHALL need a click on the page (a `POST`), never only opening it, because mail scanners open links. It SHALL record a `REMINDERS` opt-out for that customer with the link as its source, SHALL be repeatable without a second event, and SHALL never opt anyone back in.

3.5 WHEN a person with `invoice:issue` sends a payment reminder for one open receivable THEN `receivables.reminder.send` SHALL take the reminder date from the entity's local date in its accounting timezone (no caller-supplied date), check the item is open with a positive open amount, not disputed, and its party family not opted out; SHALL pin the open amount and due date as of the command into the reminder text; SHALL link to the invoice; and SHALL record a manual dunning notice. A second reminder for the same item on the same local date SHALL return the first one.

## 4. Dunning schedule (F2)

4.1 WHEN a person with `entity:manage` saves a dunning policy THEN a new revision SHALL be appended with: up to six stages, each a different offset in days relative to the due date (negative for before due; the offset is the stage's identity, so editing a policy never repeats a step), a message tone (`FRIENDLY`, `FIRM`, `FINAL`), a minimum open amount (exact decimal, non-negative) and the local send hour. A policy SHALL start inactive; activating and deactivating are separate audited commands by a person.

4.2 WHEN no policy is active THEN no automatic reminder SHALL be sent.

4.3 WHEN the daily dunning run evaluates an open receivable THEN it SHALL select at most one stage: the latest stage whose send date (due date plus offset) is on or before the run's accounting date and that is later than every stage already sent or skipped for that item.

4.4 WHEN an item is not `OPEN`, has an open amount at or below the minimum, is disputed, carries a promised date on or after the run date, belongs to an opted-out party family, or its party has no usable email channel THEN no email SHALL be sent for it, and a `SKIPPED` notice SHALL be recorded with the reason only when a stage was otherwise due. WHEN preparing one item's reminder fails for a domain reason (an invalid stored address, a missing snapshot) THEN that item alone SHALL be recorded `SKIPPED` with `send_failed:<reason>`, shown in the reminders list, and the other items in the run SHALL proceed.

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

7.2 WHEN a person with `policy:manage` creates a recurring invoice THEN the app SHALL call `projects.recurring.create` with generation mode `DRAFT`, a customer picked by name, frequency, start and optional end or cycle count, renewal kind, and lines entered with the invoice line editor. A version MAY leave out its amount: the server then works it out from the lines. Changing amounts later SHALL add a version effective from a chosen period (`projects.recurring.add_version`), never edit a past occurrence.

7.3 WHEN an occurrence generates its draft THEN each template line's item, tax code, account, unit of measure and discount SHALL carry onto the draft line. Template versions stored before this change (lines without those keys) SHALL generate exactly as they do today (`projects/recurring.rs:1046-1100`).

7.3a WHEN the worker runs the daily recurring scan THEN it SHALL be allowed with the capabilities it holds in production (`DATA_ENTRY`: drafting, not `policy:manage`); a person SHALL still need `policy:manage` to run it.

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

12.2 Every new command SHALL have exactly one row in `finance/copilot/reach/decisions.rs` (sorted) and the regenerated `reach/catalog.txt`: person-initiated sends, links and statements (`receivables.reminder.send`, `commercial.document_link.create`, `commercial.document_link.revoke`, `receivables.statement.prepare`) and freezing presentation facts (`commercial.document.capture_presentation`) `Always`; dunning policy save, activate and deactivate, sender profile save, and email preference changes `Exclude` (a model never sets up its own outbound mail, its sender identity or a customer's consent); budget and cash-class writes `Always`; the dunning run `NotForModel` and caught by `act_gate::excluded_reason`. No new command is `Offer`.

12.3 Every new read SHALL check its capability, resolve the entity from the caller's binding, page with a real cursor where it lists, and return money as text.

12.4 Every new screen SHALL follow the shared design specification (`/Users/jai/.agents/DESIGN.md`) with `@finops/ui/primitives`: one primary action per view, all states (loading, empty, error, no access), keyboard path, tabular numerals for money, status in words with an icon, never colour alone, and the spec's token check returning nothing; screenshots at 375px and 1280px in light and dark.

## 13. Mobile (optional, may move to Phase 3 parity)

13.1 WHEN a person opens an issued invoice on mobile THEN they SHALL be able to send it (same rules as 2.7 and 2.10) and share its PDF.

13.2 WHEN a person opens reports on mobile THEN the cash-flow statement and budget-vs-actual SHALL be readable.

## 14. Document links

14.1 WHEN a person with `invoice:issue` creates a link for an issued document or a statement THEN the system SHALL return an address holding a token of at least 256 unguessable bits, signed with `DOCUMENT_LINK_SECRET`, and SHALL store only the token's SHA-256. The command's stored receipt SHALL NOT contain the token. A link SHALL expire after 1 to 365 days (90 by default) and MAY be revoked at any time.

14.2 WHEN a token is opened THEN `GET /api/v2/public/documents/{token}` SHALL return a read-only JSON view of that one document and `GET .../pdf` its PDF, with the printed amounts, what is still owed, the bank details and a UPI payload from the frozen facts. The view SHALL contain no internal identifier and nothing else of the workspace. The bank details and UPI payload SHALL be left out for a quote, a credit note and a paid invoice. The PDF is the document as it was issued.

14.3 WHEN a token is malformed, forged, unknown, revoked or expired, or its document was voided, THEN every public route SHALL answer the same status, headers and body.

14.4 Every public answer SHALL carry `Cache-Control: no-store`, `X-Robots-Tag: noindex, nofollow`, `Referrer-Policy: no-referrer` and `X-Content-Type-Options: nosniff`.

14.5 The public routes SHALL be rate limited per process: 60 requests a minute per token and 600 a minute over all tokens that fail their signature. Over the limit SHALL answer 429 with `Retry-After`. Client addresses are not used, because the app cannot tell a real one from a forwarded header.

14.6 WHEN a link is opened THEN a view SHALL be recorded (what was opened and when), at most one of each kind per link per minute. No address or browser of the customer SHALL be stored.

14.7 An AI SHALL never create or revoke a link or send a document without a person's decision (`Always`).

## Out of scope (deferred, with reason)

- Customer statement emails, scheduled report emails: not in the roadmap line for this stream; the transport makes them small later.
- Bounce, complaint and delivery-status-notification processing: needs an inbound path; `GET /health` must stay the only unauthenticated route and email-in is gated in ai-operator 2c-9.
- PDF attachments, a per-workspace sender name and a reply-to header: the mail gateway has no field for them.
- Per-workspace sending domains: the gateway owns the sending address.
- A hosted payment page or any bank or payment-provider connection.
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
