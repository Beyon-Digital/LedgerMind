# Design: MT940 and CAMT.053 statement import

## Where it plugs in

| Piece | File |
|---|---|
| Parsers | `apps/core/src/finance/banking/parsers/{mt940,camt053}.rs`, registered in `parsers/mod.rs` as `("mt940", 1)` and `("camt053", 1)` |
| Shared helpers (balance check, decimal text) | `parsers/statement.rs` |
| Source kinds and connectors | `banking/types.rs` (`ImportSourceKind::{Mt940, Camt053}`, `Connector::{Mt940, Camt053}`) |
| Kind check | `banking/imports.rs` `validate_stage` |
| Database CHECKs | tenant migration `m20261226_000407_bank_statement_formats` |
| Wire decoder | `api/v2/specs.rs` (`ParseEnum` for both enums) |
| Copilot | `reach/tools/bank.rs` accepted connectors |

Nothing after the parse stage changes: rows are staged, reviewed, committed
and deduplicated as before.

## Decisions

**XML parser.** `quick-xml` 0.38.4 is already an exact-pinned dependency of
`apps/core`, optional behind the `ocr` feature. It becomes a plain dependency
(`Cargo.lock` is unchanged). No new crate. The parser builds a small element
tree with limits (depth 64, 200 000 elements) and refuses a `DOCTYPE`, so
entity expansion cannot be used against it. Considered: hand-rolled tag search
like `ofx.rs` (rejected: CAMT nests the same tag names at several levels, and
namespaces and entities need a real parser); `roxmltree` (rejected: a new
crate).

**Balance mismatch.** The existing parsers report what they found in
`ParseReport.assumptions`, which the import record keeps. A statement that
does not tie out is listed there as
`balance_mismatch:statement<n>:expected:<closing>:computed:<sum>`; one that
ties out as `balance_reconciled:statement<n>`; one that cannot be checked
(malformed rows, a missing balance) as `balance_unchecked:statement<n>:<why>`.
The rows are still returned: a person decides what to do with a statement that
does not tie out. Considered: refusing the file (rejected: a bank's own
rounding or a missing page would block every row).

**File-level refusal or malformed row.** A file that is not the pinned format,
or a statement with no opening or closing balance (MT940), is refused with a
named reason (`mt940_no_statement`, `mt940_opening_balance_missing`,
`camt053_xml_malformed`, `camt053_unsupported_version:<namespace>`, …). One
unreadable transaction is a malformed row.

**Provider reference (deduplication across files).**
CAMT: the entry's `AcctSvcrRef`, which ISO 20022 defines as unique. A split
batch uses each transaction's own `AcctSvcrRef`, else `<entry ref>/<n>`.
MT940: the bank reference after `//` is usually but not always unique, so the
key is `mt940:<account>:<value date>:<mark>:<amount>:<bank ref>`, with `#<n>`
appended when the same key repeats inside one file. Two real transactions
are then never collapsed inside a file, and the same transaction in
overlapping files is recognised. A row with no bank reference has no provider
reference and is deduplicated by file and position, as CSV rows are.

**Encoding.** MT940 that is not UTF-8 is read as ISO-8859-1 and the choice is
listed (`encoding_assumed:iso-8859-1`). CAMT follows the XML declaration
through the XML parser; content that is not UTF-8 is refused.

**Years.** MT940 dates have two-digit years: 00–79 is 20xx, 80–99 is 19xx (the
SWIFT convention).

**Reversals.** MT940 `RC` is a reversal of a credit, so money out; `RD` money
in. In CAMT the entry's `CdtDbtInd` is already the direction of the reversal
booking, so it is used as is. Both are listed (`reversal:row<n>`).

## Correctness properties

Property 1: the parsers never panic. For any bytes, `mt940::parse` and
`camt053::parse` return `Ok` or `Err`. Validates: Requirements 4.5

Property 2: MT940 amounts are exact. For any statement generated from decimal
amounts, each parsed row's amount equals the generated amount as a decimal, and
its direction equals the generated mark's. Validates: Requirements 2.3, 2.4, 4.1

Property 3: the balance report is right. For any generated statement, the
report says `balance_reconciled` exactly when the closing balance equals the
opening balance plus money in less money out. Validates: Requirements 4.2

Property 4: a CAMT batch splits only when it sums. For any entry with several
transactions, the rows are the transactions exactly when every transaction has
an amount and they sum to the entry; otherwise one row carries the entry
amount. In both cases the rows sum to the entry. Validates: Requirements 3.3, 4.1
