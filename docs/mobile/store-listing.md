# Store listing

Text for the App Store and Google Play. Every claim describes what the app does
today. `apps/mobile/__tests__/release.test.ts` checks the length limits and that
the text makes none of the claims listed under "Never claim".

## Name

LedgerMind

## Subtitle

<!-- App Store, 30 characters -->

Accounting for firms and teams

## Short description

<!-- Google Play, 80 characters -->

Invoices, bills, expenses and books, for your business or your firm's clients

## Promotional text

<!-- App Store, 170 characters. Can change without a review. -->

Photograph a bill, check what was read, and approve it. Accounting firms see what each client needs in one list.

## Keywords

<!-- App Store, 100 characters, commas without spaces -->

invoice,bills,expenses,receipt,bookkeeping,ledger,GST,accountant,payables,receivables,reports

## Description

<!-- Both stores, 4,000 characters -->

LedgerMind keeps the books of a business, or of every client an accounting firm looks after. The phone app works on the same books as LedgerMind on the web.

SALES
Write quotes, sales orders and invoices, issue credit notes, and record what customers pay. See who owes you and how late they are.

PURCHASES
Take a photo of a bill or receipt, choose one from your photos, or pick a file. LedgerMind reads it and you check every figure before anything is recorded. Enter bills by hand, raise purchase orders, and approve expense claims.

BANKING
Add a bank statement file, then review and categorise its lines and reconcile the account. LedgerMind does not connect to your bank.

BOOKS
A double-entry ledger with exact amounts. Read the profit and loss, balance sheet and trial balance, see balances by age, and close the month against a checklist.

GST
Prepare return figures from your records and export the files. LedgerMind does not file returns or submit anything to a tax portal.

COPILOT
Ask about your books in plain words. Copilot can prepare work for you. What it may record on its own is set by your workspace's rules, and new workspaces start with a person approving everything. Releasing a payment always needs a person.

FOR ACCOUNTING FIRMS
See all your clients in one list: what needs a person, bank lines to review, and what is overdue. Tap a client to open their books. Each client decides how much the firm's people may do, and can end it at any time.

SECURITY
Lock the app with Face ID, Touch ID or your fingerprint. Photos are sent without the place they were taken.

A LedgerMind account is needed. An internet connection is needed.

## What's new

<!-- First release -->

The first release of LedgerMind for phones and tablets.

## Details

| Field              | Value                                        |
| ------------------ | -------------------------------------------- |
| Category           | Business; second: Finance                    |
| Age rating         | 4+ on the App Store, Everyone on Google Play |
| Price              | Free to download. No purchases in the app    |
| Marketing address  | https://ledgerminds.site/mobile/             |
| Privacy policy     | https://ledgerminds.site/privacy/            |
| Support address    | https://ledgerminds.site/contact/            |
| Bundle and package | `app.ledgermind.mobile`                      |

## Never claim

- Filing a return, or submitting anything to a tax portal. Files are exported.
- A bank connection, a bank feed or automatic bank import.
- Sending or moving money. A payment is recorded, not made, by the app.
- Working without a connection.
- Certification or compliance the business does not hold.

## Privacy answers

The same facts as the privacy manifest in `apps/mobile/app.json`. None of it is
used for tracking or advertising. All of it is linked to the account and used to
run the app.

| What                  | Where it comes from                                          |
| --------------------- | ------------------------------------------------------------ |
| Email address         | The account, and contacts a person enters                    |
| User id               | The account                                                  |
| Financial information | The books: invoices, bills, balances, bank lines             |
| Photos                | Only a photo a person takes or chooses, without its location |
| Other content         | Notes, documents and Copilot messages                        |

- Camera: only when "Take a photo" is pressed.
- Photo library: the system's picker hands over the chosen photo only.
- Face ID and fingerprints stay on the device.
- Copilot messages, and the text of documents when AI reading is on, go to the
  workspace's AI provider. Prompts and answers are kept for audit, encrypted,
  for a year unless the workspace or the service sets another period.
- Deleting data: say how an account is deleted, once that is decided (below).

## Pictures to take

Use a sample workspace with invented names. iPhone 6.9 inch and iPad 13 inch for
the App Store; a phone, a 7 inch and a 10 inch tablet for Google Play.

1. Home
2. Add a document, with the three ways to add one
3. An invoice
4. Clients
5. Reports, "Owed to you"
6. Copilot with an approval card
