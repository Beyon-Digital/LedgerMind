# Design: standard layout

## Menu

| Section | Pages (label → web route) |
|---|---|
| Home | `/app/home` |
| Sales | Invoices `/app/money/incoming` · Quotes `/app/sales/quotes` · Sales orders `/app/tools/sales` · Payments received `/app/sales/payments` · Credit notes `/app/sales/credit-notes` · Projects `/app/tools/projects` |
| Purchases | Bills `/app/money/bills` · Expenses `/app/tools/expenses` · Purchase orders `/app/tools/purchases` · Payments made `/app/purchases/payments` · Pay bills `/app/money/payments` · Vendor credits `/app/purchases/vendor-credits` · Documents `/app/money/evidence` |
| Banking | Accounts `/app/money/bank` · To review `/app/money/bank/review` · Reconcile (today's session screen) |
| Items | Items `/app/tools/items` · Stock `/app/tools/inventory` · Warehouses `/app/tools/inventory/warehouses` |
| Reports | Reports `/app/tools/reports` · Cash flow forecast `/app/tools/treasury` · Group reporting `/app/tools/group` |
| Accounting | Chart of accounts `/app/tools/accounting` · Journal entries `/app/tools/journal` · Close books `/app/tools/close` · Fixed assets `/app/tools/assets` |
| GST | Returns and Tax setup `/app/tools/tax` |
| Contacts | All `/app/tools/contacts` · Customers `/app/tools/customers` · Vendors `/app/tools/vendors` |
| Settings | Business · Team · Tax · AI (settings, activity, automations) · Email-in · Appearance · Audit log |

New routes: `/app/sales/quotes`, `/app/sales/payments`, `/app/sales/credit-notes`, `/app/purchases/payments`, `/app/purchases/vendor-credits`, `/app/purchases/expenses/new`, `/app/money/bank/review`, `/app/tools/contacts`. Existing routes stay.

"+ New": Customer (Invoice, Quote, Sales order, Receive payment, Credit note, Customer) · Vendor (Bill, Expense, Purchase order, Pay bills, Vendor) · Other (Journal entry, Item, Upload document).

Phone bottom bar (web): Home · Inbox · + · Copilot · Menu, as large icons with no visible label (owner direction, 8 December 2026; each keeps its accessible name). The open tab is shown by a filled, accented icon with nothing behind it. On a phone, "+ New" opens a sheet from the bottom.

### The app's main pages (28 December 2026, by owner direction)

These replace the lines above for the iOS and Android app; the web is unchanged.

- **Bottom bar:** Home · Inbox · Add · Copilot · More, every tab with its name shown.
- **More** (route `/menu`): one row for each section, in the order Sales, Purchases, Banking, Tax or GST, Contacts, Items, Reports, Accounting, Settings, with a line naming what is inside. A row opens `/menu/<section>`, which lists the pages in the table above, each with one plain line. Banking and Tax open their own start pages. "Find a page" searches every page.
- **Add** (route `/create`): "Scan or upload" first, then five rows (Invoice, Bill, Expense, Payment received, Customer; what the person uses most takes their places), then "Everything else", which opens the remaining rows in the "+ New" groups.
- **Home:** one "next step" card under the title, the first that is true: payments to sort, things that need you, no bank statement yet, no invoice or bill yet. Books with nothing in them leave out "Cash in and out" and "Coming up".
- **Inbox:** each group is named ("Waiting for your OK", "Payments to record", "Finish setting up") and an empty one is not shown.

## Vocabulary

| Was | Is |
|---|---|
| Money coming in, Receivables | Invoices |
| Record receipt | Receive payment |
| Money going out, Registered bills | Bills |
| Evidence, Documents in vault, Follow the evidence | Documents |
| Bank activity, Transaction inbox | Banking, To review |
| Park, Ignore (bank line) | Set aside, Exclude |
| Tasks | Inbox |
| Committed journals | Journal entries |
| Close the month | Close books |
| Cash ahead | Cash flow forecast |
| Tax & rules, Installed rule packs | GST, Tax setup |
| Control tie-out | Reconciliation report |
| Command trail, Dead letters, Work items | Audit log |
| Adapter profiles | Depreciation methods |
| Procurement | Purchase orders |
| Ask, Ask LedgerMind | Copilot |

"GST" is the section name for India workspaces; elsewhere it reads "Tax".

## API contract

All reads are `GET /api/v2/finance/reads/<domain>/<name>`, entity-scoped like the existing suite reads, with the `{items, next_cursor}` envelope when paged (`limit`, `cursor`). Money is exact text with four decimals. Dates are `YYYY-MM-DD`.

| Id | Read or command | Shape |
|---|---|---|
| B1 | `banking/account_summaries` | items: `bank_account_id, display_name, currency, status, funding_account_id, book_balance, to_review_count` (integer) |
| B2 | `banking/review_queue?bank_account_id=` (paged) | items: `bank_line_id, bank_account_id, bank_account_name, booking_date, value_date, amount` (positive), `direction` (`IN`\|`OUT`), `currency, description, reference, payee, row_version, open_session_id` (or null), `suggestion` (null, or `{match_id, session_id, label}`) |
| B3 | command `banking.line.categorize` | payload: `bank_line_id, book_id, account_id, party_id?, tax_code?, memo, accounting_date?` → `bank_line_id, journal_id, journal_number, header_id` (or null), `deduplicated` |
| B4 | command `purchases.expense.record` | payload: `book_id, bank_account_id, expense_date, currency, amount, account_id, vendor_party_id?, tax_code?, reference?, memo, evidence_id?` → `journal_id, journal_number, header_id` (or null), `payment_id` (or null) |
| B5 | `commercial/list_with_status?kind=&bucket=&party_id=&q=` (paged) | `list_headers` fields plus `display_status` (`DRAFT`, `AWAITING_APPROVAL`, `AWAITING_PAYMENT`, `OVERDUE`, `PAID`, `VOID`, `ISSUED` for kinds without an open item), `outstanding_amount` (or null), `bill_id` (BILL only, or null). `kind`: INVOICE, BILL, QUOTE, CREDIT_NOTE, DEBIT_NOTE. `bucket` takes a `display_status` |
| B5 | `commercial/status_totals?kind=` | items: `currency, bucket, count, total` (outstanding for awaiting and overdue, gross otherwise) |
| B6 | `reporting/cash_flow_monthly?months=` (1..24, default 6) | items oldest first: `month` (`YYYY-MM`), `currency, cash_in, cash_out, net` |
| B6 | `reporting/income_statement_monthly?months=` | items: `month, currency, income, expense, net_profit` |
| B7 | `settlements/list_payments?direction=RECEIVED\|MADE&party_id=&q=` (paged) | items: `payment_id, direction, payment_date, party_id, party_name, amount, currency, method, reference, status` |
| B8 | `commercial/search_parties` (change) | each item gains `balances: [{currency, receivable, payable}]` |
| B9 | `core/search_records?q=` | items: `kind` (`INVOICE`, `BILL`, `QUOTE`, `CREDIT_NOTE`, `CONTACT`, `ACCOUNT`), `id, title, subtitle, amount` (or null), `currency` (or null), `status` (or null); at most 5 per kind |

Receivables and payables totals (current and overdue) use the existing `reporting/money_snapshot`.

### Deviations

The implementer records here any place the server differs from the table above, and why.

Server notes (2026-12-08). Route and field names are as in the table.

- B1: `book_balance` is null for an account that is not in the books' currency or has no ledger account (journal lines are in the books' currency only).
- B3/B4: a bill (money out) or invoice (money in) is drafted, issued and paid only when a tax code is given, or when money goes out to a named vendor. Otherwise one journal is posted and `header_id` and `payment_id` are null; money in with a party and no tax code is a journal (no invoice number is spent). `journal_id` is always the entry that moves the bank account. Tax returns read document tax rows, so a tax code without a party is refused (`vendor_required_for_tax`, `customer_required_for_tax`).
- B3/B4: `journal_number` is an integer, as `journal.post` returns it. B3 also returns `payment_id`.
- B3/B4: only the books' currency (`RATE_REQUIRED`); the payment lane posts amounts as book currency.
- B3/B4: a document series that requires approval refuses with `APPROVAL_REQUIRED` / `series_requires_approval`. The caller needs every capability of the steps run: journal entry `journal:post` (categorise also `bank:match`, `journal:adjust`; expense also `payment:record`); bill `bill:draft`, `bill:approve`, `bill:post`, `payment:record`; invoice `invoice:draft`, `invoice:issue`, `payment:record`; evidence also `evidence:manage`.
- B2 (added field) `recorded_entry`: null, or `{journal_id, journal_number, accounting_date, label}`: an entry already in the books that moves this bank account by the same amount and direction within 7 days and that no line explains yet. `suggestion` is unchanged.
- B3 (added optional payload) `match_journal_id`, `confirm_separate_entry`. When `recorded_entry` is set, offer "Match": send `{bank_line_id, book_id, match_journal_id: recorded_entry.journal_id}` (`account_id`, `memo` not needed; `bank:match` only; nothing is posted; same response shape). Posting such a line is refused with `FORBIDDEN` / `already_recorded:<journal_id>`; send `confirm_separate_entry: true` only when the person says it is a separate payment. A wrong or taken entry is `entry_cannot_be_matched`.
- B3/B4: a bill is made in one step only when the bill flow would let this person approve their own (the sole-approver waiver); otherwise `APPROVAL_REQUIRED` / `bill_needs_second_person`, `next_action` "enter it as a bill instead".
- B3: repeating a categorisation returns `deduplicated: true`; repeating it with another account, party, tax code or book is `IDEMPOTENCY_CONFLICT`. A line in an open session must use that session's book (`session_book_mismatch`).
- Both commands are `ALWAYS` in the AI decision table: no model tool exists, so requirement 4.5 holds by exclusion. Offering one needs an ADR-0011 amendment.
- B5: `due_date` is the open item's when there is one. `AWAITING_APPROVAL` covers submitted and approved-but-unposted bills; cancelled and duplicate bill drafts read `VOID`; written-off items read `ISSUED` with no outstanding. `PAID` rows carry `outstanding_amount` `0.0000`. Draft totals use `lines_gross_total`. `status_totals` requires `kind`.
- B6: every month in range is returned (zeros included), in the books' currency. Cash accounts are registered bank accounts plus accounts payments moved through; transfers between them are not counted.
- B7: `direction` is optional; `method` is the payment channel; `status` is `RECORDED` or `REVERSED`; `reference` may be null; refunds and chargebacks are not listed.
- B8: balances are open invoices and bills only (advances and unapplied credits are not netted); a merged-away party has none.
- B9: only active contacts and accounts.

## Correctness properties

1. `status_totals` counts and totals equal the sum of the `list_with_status` rows of that bucket. Validates 3.1.
2. A row is `OVERDUE` exactly when it has an outstanding amount and its due date is before today; `PAID` exactly when its open item is settled. Validates 3.1.
3. `account_summaries.to_review_count` equals the number of `review_queue` rows for that account. Validates 4.1, 4.2.
4. Categorising the same line twice posts one entry. Validates 4.3.
5. A recorded or categorised entry balances and moves the bank account by exactly the amount. Validates 4.3, 4.4.
6. No new read returns another entity's rows. Validates 1.7.
7. Every new command has an authority entry and a Copilot reach decision. Validates 4.5.
8. `cash_flow_monthly.net` equals `cash_in - cash_out` for every row. Validates 2.1, 2.4.
