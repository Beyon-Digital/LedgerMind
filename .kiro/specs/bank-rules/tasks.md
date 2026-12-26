# Tasks: bank rules

- [x] 1. Requirements and design
- [x] 2. `rules/types.rs` and `rules/matcher.rs` with unit tests; properties 1 and 2 in `rules/props.rs` (1.2, 1.3, 2.x)
- [x] 3. Table `bank_rules` (migration 000408) and `rules/store.rs` (1.1, 1.5, 1.6)
- [x] 4. Commands upsert, archive, reorder (1.4, 1.7, 3.x, 6.2, 6.3)
- [x] 5. Reads `list_rules`, `preview_rules`; `rule_suggestion` on `review_queue` (4.x, 6.1)
- [x] 6. `banking.rule.apply` (5.x)
- [x] 7. Auto-apply at import commit (6.4, 6.5)
- [x] 8. Authority rows, AI decisions, reach catalog, Copilot read registry (3.2, 7.x)
- [x] 9. `tests/bank_rules_db.rs`: properties 3–6 and the import, authority and auto-apply examples (8.1)
- [ ] 9a. Switching a rule off and on (3.6), a preview without a name or account (4.1a), and `posted_by_rules` on the import (6.5a); written, not compiled or tested
- [ ] 10. Web and mobile screens (the integrating session; contract in design.md, API)

## Progress log

- 2026-12-25: tasks 1-9 done. Auto-apply was first designed to run as the committing principal; the import worker is DATA_ENTRY and may not post journals, so it runs under the current authority of the person who last saved the rule with it on, and only for rules that post a journal (design.md, Auto-apply). Properties 1-2 run without a database (256 cases), 3-6 against Postgres (100 cases each). `bank_rules` was added to the table list in `tests-container/tests/schema_diff.rs`; the container suite was not compiled or run.
- Task 10 is open: the screens are wired by the integrating session.
- 2026-12-25: task 9a written. A rule that is off stays `ACTIVE` with `paused`, so its name and place are kept (migration 000411). The import command answers only after auto-apply has run, so the count read after it is final. Checked on Postgres 16 with psql; no Rust compiled.
