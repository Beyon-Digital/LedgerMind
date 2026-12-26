# Requirements: MT940 and CAMT.053 statement import

Part of Stage 5 ("pay and bank at volume") of the firm release programme.
Standing decision: a workspace has no bank or payment-provider connection;
statement FILES are imported.

## 1. Formats

1.1 The system SHALL import a SWIFT MT940 statement file through the pinned parser `mt940` version 1.
1.2 The system SHALL import an ISO 20022 `camt.053.001.02` to `camt.053.001.08` statement file through the pinned parser `camt053` version 1.
1.3 WHEN an import names source kind `MT940` THEN the system SHALL accept only parser `mt940`, and WHEN it names `CAMT053` THEN only parser `camt053`.
1.4 A bank account SHALL be able to declare connector `MT940` or `CAMT053`.
1.5 Both parsers SHALL return the same normalized rows, assumptions and unmapped fields as the existing parsers, so staging, review, commit and deduplication are unchanged.

## 2. MT940

2.1 The parser SHALL read every statement in a file (each begins at `:20:`), with or without SWIFT block envelopes.
2.2 The parser SHALL read `:25:`, `:28C:`, the opening balance (`:60F:` or `:60M:`) and the closing balance (`:62F:` or `:62M:`).
2.3 For each `:61:` the parser SHALL read the value date, the optional entry date, the mark (`C`, `D`, `RC`, `RD`), the amount with a comma decimal, the transaction type and the references.
2.4 WHEN the mark is `RC` THEN the row SHALL be money out, and WHEN it is `RD` THEN money in, and the reversal SHALL be listed in the assumptions.
2.5 The parser SHALL attach the following `:86:` to its `:61:`, joining continuation lines, and SHALL read numbered (`?20`…) and code-word (`/REMI/`…) sub-fields into the description, payee and reference.
2.6 WHEN an entry date is given THEN it SHALL be the booking date, in the year nearest the value date.

## 3. CAMT.053

3.1 The parser SHALL read every `Stmt`: the account, the opening and closing booked balances, and each `Ntry`.
3.2 For each `Ntry` the parser SHALL read the amount and currency, `CdtDbtInd`, `RvslInd`, the booking and value dates, `AcctSvcrRef`, and the remittance information and counterparty of its `TxDtls`.
3.3 WHEN an entry has several `TxDtls`, each with an amount in the entry's currency, and the amounts sum to the entry THEN the parser SHALL return one row per transaction; otherwise it SHALL return one row for the entry and say why in the assumptions.
3.4 WHEN an entry's status is not booked THEN the parser SHALL stage it as a malformed row, so it is visible and is never committed.

## 4. Exactness and refusal

4.1 Amounts SHALL be read as exact decimal text and SHALL never pass through a binary float.
4.2 WHEN a statement's rows do not carry the opening balance to the closing balance THEN the parser SHALL list `balance_mismatch` for that statement in the assumptions (the place the existing parsers report what they found), and SHALL still return the rows.
4.3 WHEN a file is not a statement of the pinned format THEN the parser SHALL refuse it with a named reason.
4.4 WHEN one row cannot be read THEN the parser SHALL return it as a malformed row with its reason and source text.
4.5 The parsers SHALL never panic, whatever bytes they are given.
