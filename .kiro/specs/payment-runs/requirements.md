# Requirements: payment runs

Stage 5 ("pay and bank at volume") of the firm release programme. Replaces
slices S1 to S3 of [suite-payments-onboarding-workbench](../suite-payments-onboarding-workbench/design.md);
[design.md](design.md) lists what changed from that design and why.

Standing decisions: files only, no connection to a bank or payment provider;
releasing a payment always needs a person; a payment is recorded only when a
statement line confirms it.

## 1. Runs

1.1 The system SHALL list the approved payment intents that could go in a run, grouped by pay date, bank account and currency, with the count and total per group and per vendor, and SHALL name the reason beside each intent that cannot (`payments/run_candidates`).
1.2 WHEN a holder of `payment:prepare` creates a run from chosen intents THEN every intent SHALL be `APPROVED` with an unexpired, unconsumed approval, SHALL have the run's pay date, bank account and currency, and SHALL be in no other open run; otherwise the request SHALL be refused naming the intent, and nothing SHALL be written.
1.3 An intent SHALL be in at most one open run (`DRAFT` or `EXPORTED`), under any interleaving.
1.4 A run's line count and control total SHALL always equal the count and exact sum of the intents in it.
1.5 WHILE a run is `DRAFT` THEN a holder of `payment:prepare` SHALL be able to remove a line or cancel the run; the intents SHALL be free for another run.
1.6 A run SHALL hold at most 100 lines, in the workspace's functional currency.

## 2. Export

2.1 Exporting SHALL be the release of every payment in the run. Only a person (a signed-in user, never a service, an MCP client or an AI call) who holds `payment:release` SHALL do it, and the act gate SHALL treat it as a floor operation (ADR-0011).
2.2 WHEN a run is exported THEN the system SHALL verify every line's bound approval, payee revision and bills under lock, consume each approval once and produce one file holding exactly the run's lines. IF any line no longer verifies THEN the export SHALL be refused naming each such line and its reason, and nothing SHALL change.
2.2.1 The masked account a payee shows SHALL be the one sealed behind it in the same workspace. Saving a payee with nothing sealed, or with another account, SHALL be refused (`payee_details_not_in_vault`, `payee_account_mismatch`), and the same SHALL be checked when payments are prepared, listed, approved, put in a run, released and exported.
2.2.2 WHEN a payment is prepared THEN the approver SHALL be shown the account, the name the file will state and whether that name differs from the vendor's (`payee_account`, `payee_name`, `payee_name_differs`). A payment whose approver was shown no name (`payee_name_not_shown`), or another one (`payee_name_changed`), SHALL NOT be exported.
2.2.3 From the check of a payee until its payment is written, the payee SHALL NOT change. No API key SHALL store bank details or save a payee.
2.2.4 A payment made by hand (`SANDBOX`) goes to no account the system knows, so 2.2.1 and 2.2.2 SHALL NOT apply to it. It MAY name no payee. It SHALL then say how it was paid: cash, cheque, bank transfer, UPI or other. A cheque SHALL have its number. The approver SHALL be shown this instead of an account, and it SHALL be part of what they approve. A reference that comes with the payment MAY be added once, when it is recorded.
2.2.5 Reads of a recorded payment SHALL give its method and the person's own reference, never an internal name or id. A vendor's list of payees SHALL say for each whether usable details are in the vault (`details_stored`).
2.3 The system SHALL offer two formats: ISO 20022 `pain.001.001.03`, and a CSV for Indian NEFT and RTGS bulk upload.
2.4 Every amount in a file SHALL be the intent's exact amount in whole minor units, never rounded; the file's count and total SHALL equal the run's.
2.5 Payee and paying account numbers SHALL be read only through the bank-detail vault and SHALL appear only in the downloaded file: in no payload, receipt, audit row, log, response or other table. WHEN `FINANCE_SECRETS_KEY` is unset THEN export and download SHALL fail closed.
2.6 A holder of `bank:import` SHALL be able to seal the paying account's own number and routing code. WHEN they are missing THEN export SHALL be refused by name.
2.7 The system SHALL NOT store the file. A download SHALL be an audited command by a person who holds `payment:release`, SHALL rebuild the file from what the export pinned, and SHALL refuse when its SHA-256 differs from the recorded one.
2.8 Exporting and downloading SHALL make no network call.

## 3. After export

3.1 WHILE an intent is in an exported file THEN no other path SHALL clear, write off, close or void the bill amounts it pays (`in_payment_file:<run id>`).
3.2 A payment SHALL be recorded only when a person with `payment:record` confirms a line against a bank statement line: money out, the same bank account, currency and exact amount. The payment and the match SHALL be one transaction, at most once.
3.3 The review queue SHALL show, on a statement line, the exported payments it could confirm, best first. A payment reference found in the line's text SHALL rank first.
3.4 WHEN someone categorises a statement line that could confirm an exported payment (by hand, by a bank rule or through the Copilot) THEN the system SHALL refuse (`confirms_payment_run`) unless the caller says it is a separate payment.
3.5 WHEN the bank returned a payment THEN a person with `payment:record` SHALL mark the line returned with a reason; its bills SHALL be payable again and no journal SHALL be posted.
3.6 A run SHALL close when every line is paid or returned.

## 4. AI reach

4.1 No run command SHALL be offered to a model. Export is `Floor`; download, marking a line returned and storing the paying account's details are refused by the gate before any policy; creating, trimming and cancelling a run always need a person.
