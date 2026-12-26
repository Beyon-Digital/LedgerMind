# Tasks: MT940 and CAMT.053 statement import

- [x] 1. Requirements and design
- [x] 2. `parsers/statement.rs`: decimal text and the balance report (4.1, 4.2)
- [x] 3. `parsers/mt940.rs` with unit tests and fixtures (2.x, 4.x)
- [x] 4. `parsers/camt053.rs` with unit tests and fixtures (3.x, 4.x)
- [x] 5. Property tests 1–4 in `banking/format_props.rs`
- [x] 6. Source kinds, connectors, kind check, migration 000407, wire decoder, Copilot connectors (1.3, 1.4)
- [x] 7. End-to-end import of both fixtures in `tests/bank_rules_db.rs` (1.1, 1.2, 1.5)

## Progress log

- 2026-12-25: tasks 1-7 done. `quick-xml` 0.38.4 became a plain dependency (it was optional behind `ocr`), which adds one entry to `tests-container/Cargo.lock`. Unit tests, properties 1-4 (256 cases) and the end-to-end import of both fixtures through the import worker pass. The container suite was not compiled or run; `finance_bank_import.rs` got a shim for `banking::xml`, which it cannot path-include. Client format lists (web, mobile) are left to the integrating session.
- 2026-12-26: found on a live server: staging a file always queued the job that commits it, so the worker put the lines in while the import screen still asked the person to check them. `banking.import.stage` takes `review`: with it nothing is queued and only `banking.import.commit` puts the lines in. The web and mobile import screens send it; imports nobody checks are unchanged.
