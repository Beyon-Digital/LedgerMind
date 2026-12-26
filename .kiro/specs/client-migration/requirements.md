# Requirements: client migration

Bring a client's books in from Tally, Zoho Books or QuickBooks: accounts,
contacts, the trial balance on a date, and the invoices and bills still open on
it. A person uploads the exports, checks what was understood, and posts it all as
one batch that can be undone.

## 1. Files

1. A person who may post journals SHALL be able to start an import by naming the source and the date the books are taken over.
2. The system SHALL take the source's own export files, uploaded like any document, and read them in the worker. No file or row SHALL travel in a command.
3. The system SHALL accept Tally's masters as XML, and tables as CSV, tab-separated text or Excel (`.xlsx`).
4. WHERE the vendor publishes no column headings, the system SHALL suggest which column is which and SHALL NOT use a file until a person has confirmed it.
5. IF a file cannot be read, or a row in it cannot be used, THEN the system SHALL say which and why, in words.
6. WHEN the same file is added twice to an import, the system SHALL keep one.

## 2. Review

1. The system SHALL propose, for every source account, an account of this workspace or a new one, and for every contact, an existing contact or a new one. A person SHALL be able to change any of them.
2. The system SHALL show what will be created, what will be used, every total, and every reason the import cannot be posted yet, in words.
3. The review SHALL write nothing.
4. WHERE a customer or supplier is in credit, the system SHALL move the credit to the workspace's advance account, and SHALL say so.

## 3. Posting

1. The worker SHALL post the reviewed import as one command, under the authority the person has at that moment: accounts, contacts, one opening journal, and one invoice or bill for every open item.
2. IF the files, the choices or the books changed since the review, THEN the system SHALL post nothing and ask for a new review.
3. The migrated trial balance SHALL equal the source's to the last digit, account by account, credits moved under 2.4 apart.
4. The open items SHALL add up to the receivables and payables control accounts.
5. The system SHALL take up to 2,000 accounts, 10,000 contacts and 5,000 open items a side.
6. IF posting fails, THEN nothing SHALL be posted, and the person SHALL see why.

## 4. Undoing and repeating

1. WHEN an import is reversed, every balance on every date and every open item SHALL be as it was before. Accounts and contacts stay, with nothing on them.
2. IF an open item has been paid or allocated, THEN reversing SHALL be refused, naming it.
3. Running the same files again SHALL create no account, contact, journal, invoice or bill a second time.

## 5. Honesty about formats

1. The system SHALL say, for each source and file, whether the vendor documents its layout.

## Not in this stage

Transaction history (vouchers, past invoices and payments), stock, foreign-currency
open items, and tax codes. A tax balance comes over on its account.
