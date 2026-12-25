# Design: client migration

Code: `apps/core/src/finance/client_import/`. Routes: `/api/v2/finance/imports`.
It is not `finance/migration`, which moves a workspace between versions of this
product.

```
upload (media) -> file row -> [worker] read -> staged rows
     -> choices -> review (pure plan) -> post request -> [worker] one command
```

## What the vendors document

Read on 2026-12-25 from the vendors' own public pages.

| Source | Documented | Not documented, so a person confirms it |
|---|---|---|
| Tally | XML envelope; `GROUP` and `LEDGER` with name and `PARENT`; `OPENINGBALANCE`; contact tags; dates as `YYYYMMDD`; the 28 built-in groups and their places; the option "Export closing balance as opening balance" | the sign of `OPENINGBALANCE`; bill-wise openings inside a ledger (`BILLALLOCATIONS.LIST` is documented for vouchers only, with `NAME`, `BILLTYPE`, `AMOUNT`; `BILLDATE` and `OPENINGBALANCE` appear only as names in the developer reference) |
| Zoho Books | exports as CSV, XLS, XLSX; a backup of CSV files; UTF-8; the account types | every column heading; whether an invoice export has a row per line; the trial balance's layout |
| QuickBooks Online | "Export data" gives Excel files in a zip; the chart import's columns Account Name, Type, Detail Type, Number, with sub-accounts as `Main account: sub-account` | headings of every exported report; the full list of account types |
| QuickBooks Desktop (IIF) | tab-separated, heading rows that start with `!` | the headings themselves; not supported |

Pages: help.tallysolutions.com (`sample-xml`, `understanding-tally-xml-tags`,
`xml-integration`, `export-data-in-tally`, `ledgers-and-groups-in-tallyprime`);
zoho.com/books help (`export`, `import`, `backup-your-data`, `chart-of-accounts`,
`opening-balances`) and API (`chart-of-accounts`); quickbooks.intuit.com help
("Export your QuickBooks Online data", "Import your chart of accounts", "IIF
Overview"). Intuit's API pages did not load without a browser.

So nothing depends on a heading we guessed. Known spellings only fill in a
suggestion, the first rows are shown beside it, and a file counts once a person
has confirmed it. For Tally the suggestion is "negative is a debit", as in the
documented voucher example. A wrong sign leaves the totals balanced, so the
review also warns when assets come out as credits.

## Reading

`table.rs` turns CSV, tab-separated text or the first sheet of a workbook into
cells, finds the heading row, and reads amounts and dates. Amounts are exact:
`1,23,456.00`, `(500.00)`, `500.00 Cr` and a currency sign are understood;
anything else is a problem with its row, never a guess. A date that could be day
or month first is asked about. Excel needs the build with document reading; the
others are told to save as CSV.

`tally.rs` streams the XML, so a large file is not held as a tree. A `DOCTYPE` is
refused. Ledgers under Sundry Debtors and Sundry Creditors are contacts; their
openings together are the control balances. A ledger whose bills do not cover its
opening gets one more item for the rest.

## The plan

`plan.rs` is pure: staged rows, choices and the books as they are give the same
plan every time. It uses `chart_plan::plan` for accounts and `opening::check` for
the batch, so the rules are the ones other screens follow.

- An account matches by number and name, else by name and type, else it is new. A number the chart gives to something else is not taken; a free one is.
- The source's receivable and payable accounts go to the workspace's control accounts.
- Several source accounts may go to one account; their balances are added.
- A contact matches by tax number, else by name. An existing contact keeps its details; it only becomes a customer or supplier if it was not one.
- A detail that this workspace cannot store (a phone number with letters) goes into the contact's notes.

A digest of the plan goes with the request to post. The worker plans again under
a lock on the chart and refuses if the digest differs.

## Posting

`setup.import.post` is an internal command: the worker runs it as the person who
asked, whose access is resolved again at that moment. In one transaction it
applies the chart plan, creates contacts through the party import, and calls the
opening-balance writer (`setup/opening.rs`) with larger limits. A book has one
posted opening batch, so a second import is refused until the first is reversed.
Reversing is the existing `setup.opening.reverse`, also run by the worker.

Reading and posting happen beside the worker's pass (`jobs/beside.rs`, shared with
webhooks and exports): one task per workspace, a few workspaces at once.

A step holds a lease. If the worker stops, the step runs again; posting is one
command with a fixed key, so running it again answers with the first result.

## Data

Tenant 000461: `client_imports`, `client_import_files`, `client_import_rows`,
`client_import_choices`. What was posted is in `opening_batches`.

## Alternatives set aside

- Reusing the chart CSV and party import commands from the browser: they are bounded by the 64 KiB payload, and three commands cannot be undone as one.
- Removing accounts and contacts on reversal: the reversed journal still names the accounts, and history is never rewritten.

## Properties

1. The migrated trial balance equals the source's to the last digit: for every account, the sum of the source balances sent to it; for a control account and its advance account together, the same. (3.3)
2. When a plan has no problems, its open items add up to the control balances. (3.4)
3. Reversing a posted import restores every balance on every date and leaves no open item. (4.1)
4. Planning the same files against the books they produced creates no account and no contact; posting them again is refused. (4.3)
5. An amount is read exactly or refused: writing it with western or Indian grouping, brackets, a minus sign, or Dr and Cr and reading it back gives the same number. (1.5)
6. A date is read as the same day in every written form, and one that could be two days is never guessed. (1.5)
7. A Tally file's ledgers, balances and bills are read back whatever the order of tags and however they are escaped. (1.3)
