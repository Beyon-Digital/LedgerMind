# Design: payment runs

Code: `apps/core/src/finance/payment_runs/`. Migration `m20261225_000410_payment_runs`.

| File | Holds |
|---|---|
| `types.rs` | formats, states, the pinned material a file is built from |
| `files/` (pure) | `pain001.rs`, `neft_csv.rs`, `text.rs` (character set, amounts), `payee.rs` (account and routing shapes) |
| `store.rs` | rows and SQL |
| `service.rs` | create, remove line, cancel, export, mark returned, download, paying-account details |
| `confirm.rs` | which exported payment a statement line could be, and booking it |
| `guard.rs` | the block on bills that are in a file |

## What changed from the suite design, and why

| Suite design (S1 to S3) | As built | Why |
|---|---|---|
| A run proposes lines from due bills and creates its own `FILE` intents, approved inside the run. | A run groups intents already prepared and approved by `payments.prepare` and `payments.approve`. | The programme's instruction. The existing approval binds each payment's exact material, so nothing is approved twice. Proposing from due bills can be added later as a batch of `payments.prepare` calls. |
| A line that no longer verifies at export is left out and the rest exported. | The export is refused, naming the lines; a person removes them and exports again. | What is exported is exactly the run and total the person saw. |
| A person records each line `PAID` with a bank reference. | A line is paid only by matching a statement line. | Standing decision: no payment without a statement line. |
| Every live intent reserves its bills. | Only intents in an exported file block their bills; export re-checks every bill under lock. | Money can only leave through a file, so two prepared intents for one bill are harmless until one is exported. Blocking from prepare would change today's single-payment flow and needs a new cancel command. |
| Formats are extension-pack rows. | Two formats in code, with a pinned writer version. | Nothing to configure yet. Bank-specific layouts become pack rows when the owner supplies a bank's specification. |
| IMPS, a mode override. | NEFT, and RTGS from 2,00,000.00. | Asked for; IMPS limits differ by bank. |

## Lifecycle

Run: `DRAFT` to `EXPORTED` to `CLOSED`, or `DRAFT` to `CANCELLED`.
Line: `INCLUDED` to `IN_FILE` to `PAID` or `RETURNED`; `INCLUDED` to `REMOVED` or `CANCELLED`.
Intent (new edges): `APPROVED` to `RELEASED_TO_FILE` to `PAID` or `FILE_RETURNED`.

A partial unique index on `payment_run_lines (intent_id)` over the states
`INCLUDED`, `IN_FILE` and `PAID` is what holds 1.3 under concurrency.
`payments.release` refuses an intent that is in an open run (`in_payment_run`).
A released intent stays a scheduled outflow for treasury until it is paid or
returned.

## Export

One transaction: lock the run, then its intents by id, then the bills by id
(the order every clearing path uses: bills last). Each intent goes through the
same binding check and one-time approval consumption as `payments.release`
(shared as `intents::verify_and_consume`), and its staged provider effect is
cancelled so nothing can ever dispatch it. Each bill has to be open, not on
hold, and have room for everything in files including this run. Then the vault
references, names, references and file header are pinned on the run and lines,
the bytes are built in memory, and only their SHA-256 is stored.

The file is built from pinned values alone, so a download after a payee was
renamed or re-registered gives the same bytes. Vault rows are append-only, so a
pinned reference always opens.

## File formats

Common: text is reduced to the ISO 20022 basic Latin set (`A-Z a-z 0-9 / - ? : ( ) . , ' +` and space);
accented letters lose the accent, anything else becomes a space. The payee name
is the account holder sealed with the bank details, else the vendor's name. The
payment reference is `LM` and 16 hex digits of the line id: the bank usually
returns it on the statement, which is how a line is recognised.

**`pain.001.001.03`**

| Element | Value |
|---|---|
| `GrpHdr/MsgId` | `LM` + first 30 hex digits of the run id |
| `GrpHdr/CreDtTm` | export time, UTC, whole seconds |
| `NbOfTxs`, `CtrlSum` | in `GrpHdr` and in each `PmtInf` |
| `InitgPty/Nm`, `Dbtr/Nm` | the workspace's legal name (70) |
| `PmtInf` | one per payment method; `PmtInfId` = `MsgId` + `-1`, `-2` |
| `PmtMtd`, `BtchBookg` | `TRF`, `false` (one statement line per payment, which 3.2 needs) |
| `PmtTpInf` | India: `SvcLvl/Cd` `NURG` (NEFT) or `URGP` (RTGS, with `InstrPrty` `HIGH`), `LclInstrm/Prtry` `NEFT` or `RTGS`. Euro, all IBANs: `SvcLvl/Cd` `SEPA`. Otherwise absent |
| `ReqdExctnDt` | the pay date |
| `DbtrAcct`, `CdtrAcct` | `IBAN` when it is a valid IBAN, else `Othr/Id` |
| `DbtrAgt`, `CdtrAgt` | IFSC as `ClrSysMmbId` with `ClrSysId/Cd` `INFSC`; a BIC as `BIC`; the debtor's `Othr/Id` `NOTPROVIDED` when an IBAN has no routing code |
| `ChrgBr` | `SLEV` for SEPA, else absent |
| `EndToEndId` | the payment reference (also `InstrId`) |
| `InstdAmt` | minor units of the currency, no rounding |
| `RmtInf/Ustrd` | the bills' numbers (140) |

**NEFT and RTGS CSV** (rupees only; UTF-8, comma, CRLF, header row, every field quoted)

`Payment Method, Beneficiary Name, Beneficiary Account Number, IFSC, Amount, Pay Date (DD/MM/YYYY), Debit Account Number, Payment Reference, Remarks`.
A text cell that a spreadsheet would run as a formula starts with a space.

Method: `RTGS` from 2,00,000.00, else `NEFT`. An IFSC is `^[A-Z]{4}0[A-Z0-9]{6}$`,
an Indian account number 5 to 20 digits.

### Compared with a bank's published guide

ANZ's "Payment using ISO20022, India" was read on 25 December 2026. It is one
bank; others differ.

| Point | ANZ India | Our file |
|---|---|---|
| Message | `pain.001.001.03` | same |
| IFSC | `ClrSysMmbId/MmbId` for both agents, no `ClrSysId` in its samples | same, with `ClrSysId/Cd` `INFSC` |
| RTGS | from INR 200,000 with `InstrPrty` `HIGH` and `SvcLvl/Cd` `URGP` | same |
| NEFT | no priority or service level asked for | `SvcLvl/Cd` `NURG` |
| `EndToEndId` | at most 20 letters and digits | 18 |
| Accounts | `Othr/Id` | same |
| `BtchBookg` | `true` only for payroll | `false` |
| LEI of payer and payee | asked for on NEFT and RTGS (`OrgId/Othr`, scheme `LEIC`) | **not written**: LedgerMind holds no LEI |
| Beneficiary type | asked for (scheme `BENEFICIARY Type`) | **not written** |
| Payee country | mandatory when the payee banks with ANZ India, and wherever an address is given | **not written** |
| `ChrgBr` | `DEBT` in its samples | absent for India |

An owner should have their bank test one file before relying on the format.

## Confirming a payment

`banking.line.categorize` takes `payment_run_line_id`. In its one transaction it
moves the intent to `PAID` (which lifts the block on its bills), records the
payment through `settlements::payments::record` with the intent's own targets,
marks the run line paid and closes the run when it is the last, and matches the
statement line to the payment's journal. Its receipt is the ordinary
categorisation receipt, so sessions, the queue and the reports need no change.

A statement line could confirm a run line when it is money out of the run's bank
account, in its currency, for its exact amount, and booked from the day before
the pay date to 10 days after. A line whose text holds the payment reference
ranks first. The categorise command refuses such a line when it is given an
account instead, so a bank rule set to auto-apply cannot book the payment twice.

Known limit: a bank that debits the whole file as one amount gives one statement
line for many payments, which cannot be confirmed yet. `BtchBookg` asks for
single bookings; the CSV has no such field.

## Correctness properties

Property 1: a run's count and control total equal those of the intents in it,
after any sequence of creating and removing lines, through export.
Validates: Requirements 1.4, 1.5

Property 2: an intent is in at most one open run, whatever order runs are
created, trimmed, cancelled and exported in, also when two runs are created at
once. Validates: Requirements 1.2, 1.3

Property 3: a file is exact. For any valid lines, in either format, reading the
file back gives exactly the lines' payee, account, routing code, method,
reference and amount, and the count and total equal the exact sums; building it
again gives the same bytes. Validates: Requirements 2.3, 2.4, 2.7

Property 4: every generated `pain.001` satisfies the message schema.
Validates: Requirements 2.3

Property 5: a confirmed payment is booked once, for exactly the intent's bills;
a returned one books nothing; while in the file its bills cannot be cleared any
other way. Validates: Requirements 3.1, 3.2, 3.5, 3.6
