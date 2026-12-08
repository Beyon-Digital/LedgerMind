# Requirements: standard layout

Decision record: `docs/finance-os/adr/0014-standard-accounting-layout.md`.

## 1. Navigation

1.1 The web and mobile apps SHALL offer the sections Home, Sales, Purchases, Banking, Items, Reports, Accounting, GST, Contacts, in that order, with Copilot and Inbox above them and Settings below.
1.2 WHEN a section is current THEN the web sidebar SHALL list that section's pages (design.md, Menu).
1.3 The shell SHALL offer a "+ New" control on every signed-in screen, grouped Frequent, Customer, Vendor, Other. Frequent SHALL be the three the person uses most.
1.4 WHEN a person opens `/app` THEN the system SHALL show Home.
1.5 WHEN a person opens a removed address THEN the system SHALL redirect to its replacement.
1.6 Every user-visible name SHALL follow the vocabulary table in design.md.
1.7 WHEN a person searches (⌘K) THEN the system SHALL find pages, invoices, bills, contacts and accounts, showing only what the person may read.

## 2. Home and Inbox

2.1 Home SHALL show, in order: Needs you (first five and a count; hidden when empty), cards for bank accounts, invoices owed to you, bills to pay and profit and loss, a six-month cash in and out chart, and Coming up.
2.2 Home's layout SHALL be the same for every person.
2.3 The Inbox SHALL have the tabs "Needs you" and "Done for you", keeping Undo, Correct and "Looks right".
2.4 Money SHALL be shown grouped with its currency symbol (the ISO code where no symbol names one currency), exactly and never rounded, and never animated.

## 3. Lists and flows

3.1 Invoice, bill, quote and credit lists SHALL show a status per row and status filters with totals.
3.2 The new invoice screen SHALL offer "Save draft" and "Save and issue", with a one-line confirmation before issuing.
3.3 The new bill screen SHALL use one "Save" action, and SHALL offer "Save and approve" only to a person who may do every step it runs. A workflow that requires another person SHALL still require them.
3.4 The system SHALL list payments received and payments made.
3.5 The contacts list SHALL show what each party owes and is owed.

## 4. Banking

4.1 The system SHALL show each bank account's book balance and how many lines await review.
4.2 The system SHALL list lines awaiting review across statement sessions.
4.3 WHEN a person categorises a line THEN the system SHALL post the entry, mark the line matched, and do so at most once.
4.4 The system SHALL record an expense that has already been paid in one step.
4.5 An AI call to either write SHALL be judged by the workspace's policy set like any other write.

## 5. Ready to trade

5.1 A new workspace SHALL be able to issue, pay and categorise with no setup: the system SHALL add a numbering series per document kind and an account behind each posting role, adding only what is missing, never changing what a workspace already has, and requiring no approval.
