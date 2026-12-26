# Client migration

Brings a client's books in from Tally, Zoho Books or QuickBooks as one opening
batch that can be undone. Spec: `.kiro/specs/client-migration/`. Client:
`packages/api-client/src/migration.ts`. For people with `journal:post`; posting
also takes `party:write`, `invoice:issue` and `bill:post` when there are contacts,
invoices or bills to create.

## Steps

1. `POST /api/v2/finance/imports` `{source, as_of_date}`, with `x-book-id`. The date must be in an open period.
2. Upload each export as media, then `POST /imports/{id}/files` `{media_id, role}`. `GET /imports/formats` says which files and where to find them.
3. The worker reads it. `GET /imports/{id}` shows the headings, the first rows and the suggested columns.
4. `POST /imports/{id}/files/{file}` `{settings, confirmed}`: correct the columns, say whether the day or month is first, and confirm. Nothing counts until it is confirmed.
5. `GET /imports/{id}/review`, and `/review/accounts`, `/contacts`, `/invoices`, `/bills` for the long lists. `POST /imports/{id}/choices` changes where an account or contact goes.
6. `POST /imports/{id}/post` `{digest}` with the review's digest. The worker posts it; `state` becomes `posted`, or `open` with `problem` in words.
7. `POST /imports/{id}/reverse` `{reason}` undoes it, unless an item has been paid.

## Which exports are certain

| Source | Certain from the vendor's pages | Check on the review |
|---|---|---|
| Tally masters (XML) | groups, ledgers, opening balances, contact details, dates | which sign is a debit; the open bills inside a ledger |
| Zoho Books (CSV, XLSX) | account types | every column |
| QuickBooks Online (XLSX, or saved as CSV) | sub-accounts as `Main account:sub-account` | every column; account types |
| Zoho Books `.xls`, QuickBooks Desktop `.iif` | | not read: save as `.xlsx` or CSV |

In Tally, turn on "Export closing balance as opening balance" and end the period
on the opening date.

## What happens to what

- Accounts match by number and name, then by name and type; the rest are created. Receivables and payables go to the workspace's control accounts.
- Contacts match by tax number, then by name. Details this workspace cannot store go to the contact's notes.
- Each unpaid invoice or bill becomes a real one, without tax, so ageing and payments work on it. A customer or supplier in credit goes to the advance account.
- What a Tally ledger's bills do not cover becomes one item named "Opening balance".
- Undoing keeps accounts and contacts, with nothing on them.

Limits: 20 files, 60,000 rows a file, 2,000 accounts, 10,000 contacts, 5,000 open
items a side. Not brought over: past transactions, stock, foreign-currency open
items, tax codes (a tax balance comes over on its account).

## Running it

- Needs file storage with the same settings on the API and `core-worker`. Excel needs a build with document reading (`ocr`); others say to save as CSV.
- The lane `setup.imports` works beside the worker's pass: one task a workspace, two workspaces at once. Reading holds a 10-minute lease and posting a 60-minute one; if a worker stops, the step runs again and posting answers with its first result.
- Files are read in the isolated document process, like uploaded documents: two at a time on a worker, 100 seconds each. A file that stops its reader three times ends as failed.
- Posting is one transaction, so a large import holds the chart of accounts against other changes while it runs.
- An import stuck in `posting` with a lease in the past means no worker is serving the workspace.
