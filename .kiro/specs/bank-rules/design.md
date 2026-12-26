# Design: bank rules

## Shape

```
banking.rule.upsert / archive / reorder ──► bank_rules (tenant table, migration 000408)
                                               │
review_queue ─┐                                ▼
preview_rules ┼──► rules::matcher (pure Rust: one definition of "matches" and "wins")
banking.rule.apply ┘                           │
import commit (auto-apply) ────────────────────┘
        │
        └──► quick_entry::categorize_line  (one `banking.line.categorize` command per line)
```

| Piece | File |
|---|---|
| Types, validation | `apps/core/src/finance/banking/rules/types.rs` |
| Matching (pure) | `rules/matcher.rs`; properties in `rules/props.rs` |
| Rows and SQL | `rules/store.rs` |
| Commands | `rules/service.rs` (upsert, archive, reorder, apply, auto-apply) |
| Table | `migrations/tenant_template/src/m20261226_000408_bank_rules.{rs,sql}` |
| Routes | `api/v2/suite/mod.rs` (commands), `api/v2/suite/reads.rs` (reads) |
| Authority | `finance/commands/authority.rs` |
| AI decisions | `finance/copilot/reach/decisions.rs`, `reach/catalog.txt` |

## Decisions

### Where matching is defined

Considered:

1. **SQL only** (a lateral join in the review queue and the preview). One
   round trip, but "contains, ignoring case and spacing" in SQL and the same
   rule in the apply path would be two definitions, and the pure properties
   could only be tested with a database.
2. **Mark lines at commit** (a `suggested_rule_id` written when the import
   commits). The mark goes stale the moment a rule is edited, archived or
   reordered, and committed bank lines are frozen by trigger.
3. **Pure Rust matcher, evaluated at read time** (chosen). The reads load the
   workspace's active rules (at most 200) and the page of lines, and call
   `rules::matcher`. The apply path and the import path call the same
   function. A suggestion is always current, nothing is stored per line, and
   the rule "which one wins" has one definition with property tests that need
   no database.

"Marked as suggested by rule <name> at import commit" is therefore true from
the moment the lines exist: the review queue computes `rule_suggestion` for
every line it returns.

### How a line is categorised

`banking.line.categorize` is the only thing that posts. Reconciliation
sessions, the "already recorded" check and the review queue all find a line's
categorisation by that operation's receipt, so a rule never writes the ledger
or the line itself. `banking.rule.apply` and auto-apply call
`quick_entry::categorize_line` once per line, each its own command, receipt
and transaction.

Considered: one transaction for the whole batch (rejected: one refused line
would roll back the others, the journal identity derives from the command so
two lines cannot share one, and the receipt per line is what the rest of the
system reads).

The idempotency key of each line's command is
`bank-rule:<m|a>:<rule id>:<rule version>:<line id>:<line version>` (`m`
applied by a person, `a` automatic). The line version is there because a line
released back to the queue must not replay its old entry. The key makes a retry
replay the same receipt, and it is the durable record of which rule, at which
version, categorised the line, written in the same transaction as the entry.

`banking.rule.apply` then records its own receipt whose result is the per-line
report. Order of work: check the caller, load rules and lines in one
read-only transaction, categorise line by line, record the receipt. A retry
with the same key replays the first report; a retry with a new key finds every
line no longer awaiting review and reports `ALREADY_CATEGORISED`.

Per-line outcomes: `CATEGORISED` (journal id and number), `ALREADY_CATEGORISED`,
`REFUSED` with one of `line_not_found`, `no_rule_matches`,
`rule_no_longer_wins:<rule id>`, `rule_changed`,
`line_not_awaiting_review:<status>`, or the refusal
`banking.line.categorize` gave (for example `FORBIDDEN:already_recorded:<journal>`,
`RATE_REQUIRED:foreign_currency_not_supported:<currency>`).

The memo of the entry is the rule's memo, else the line's description, else
its payee, else the rule's name (255 characters at most).

### Auto-apply (owner decision recorded here)

Lines a rule matches are **suggested, not posted**. A rule posts on its own
only when its `auto_apply` flag is on. The flag is off by default, and can be
turned on only by a signed-in person (never a service principal, and no AI
tool exists for rule management) who holds `bank:match`, `journal:post` and
`journal:adjust`: the capabilities needed to categorise that line by hand.
Who last saved the rule with the flag on, and when, is kept on the rule
(`auto_apply_set_by`). Editing such a rule needs the same rights and makes the
editor that person, so nothing posts in the name of someone who never saw what
the rule now says.

It is also limited to rules whose entry is a journal. A tax code, or money out
to a contact, makes `banking.line.categorize` draft and issue a bill or an
invoice and approve it under the sole-approver waiver; those keep a person's
click every time (`auto_apply_needs_a_journal_rule`).

When an import commits, the new lines whose winning rule has auto-apply on are
categorised through `banking.line.categorize`. **Whose authority:** the import
job runs as the worker's service principal, which is `DATA_ENTRY` and may not
post journals. Considered:

1. *The committing principal.* The worker commits every normal import, so
   nothing would ever post.
2. *A system context with the three capabilities.* It would post with
   authority no catalog row grants, and go on after the person who asked for
   it had left.
3. *The person who last saved the rule with auto-apply on, resolved from the catalog at that
   moment* (chosen). Agent runs already work this way (`run_as_user_id`). The
   receipt names that person, its channel is `WORKER` and its key starts
   `bank-rule:a:`, so an automatic entry is told apart from a click. A person
   who has lost the membership or the role resolves without the capability,
   and the line stays in the review queue with its suggestion.

A refusal never fails the import. At most 100 lines are categorised per
commit; the rest stay suggested. Auto-apply runs once, after the commit that
created the lines, not on a replay of it.

Payment release is untouched: categorising records money that has already
moved.

### Priority

`priority` is a positive integer, lower first. Ties are allowed and broken by
`created_at`, then `rule_id`, so the order is total without a uniqueness
constraint that a reorder would have to dance around. `banking.rule.reorder`
takes every active rule id in the wanted order and writes 1..n.

### Archive

Archive is terminal for that rule (status `ARCHIVED`, frozen by the table's
guard). Its name becomes free for a new rule.

### Authority and AI reach

| Operation | Boundary (`authority.rs`) | Handler also requires | AI decision |
|---|---|---|---|
| `banking.rule.upsert` | `bank:match` | `journal:post`; for `auto_apply`: a user, `journal:adjust`, a journal-only outcome | ALWAYS |
| `banking.rule.archive` | `bank:match` | `journal:post` | ALWAYS |
| `banking.rule.reorder` | `bank:match` | `journal:post` | ALWAYS |
| `banking.rule.apply` | `bank:match` | per line, what `banking.line.categorize` requires | ALWAYS |

`ALWAYS` means no tool is offered and no policy set can allow it without a
person. A model reads `banking.list_rules` and `banking.preview_rules`
(mirrored into the Copilot read registry) and proposes
`bank.categorize_line` per line, which is held for a person: that is the
governed gate `banking.line.categorize` uses today.

Reads need one of the capabilities the review queue accepts
(`bank:import`, `bank:match`, `report:export`, `audit:read`).

## Data

`bank_rules` (tenant schema):

| Column | Type | Notes |
|---|---|---|
| `rule_id` | UUID PK | derived from the creating command |
| `entity_id` | UUID | |
| `name` | VARCHAR(120) | unique among active rules of the entity |
| `status` | VARCHAR(16) | `ACTIVE`, `ARCHIVED` |
| `priority` | INTEGER | > 0 |
| `direction` | VARCHAR(4) | `IN`, `OUT` |
| `text_op` | VARCHAR(16) | `CONTAINS`, `EQUALS`, `STARTS_WITH` |
| `text_value` | VARCHAR(255) | as typed, trimmed |
| `amount_min`, `amount_max` | NUMERIC(28,4) NULL | equal for "exactly" |
| `bank_account_id` | UUID NULL | |
| `account_id` | UUID | chart account |
| `tax_code` | VARCHAR(64) NULL | |
| `party_id` | UUID NULL | |
| `memo` | VARCHAR(255) NULL | |
| `auto_apply` | BOOLEAN | default false |
| `auto_apply_set_by`, `auto_apply_set_at` | UUID, TIMESTAMPTZ | who last saved it on; set exactly while it is on |
| `created_/updated_/archived_` `command_id`, `by_kind`, `by_id`, `at` | | |
| `row_version` | BIGINT | optimistic concurrency |

No per-line table: provenance is the categorise receipt's idempotency key.

## API

Commands (`POST /api/v2/finance/commands/<operation>`, body
`{idempotency_key, payload}`); money is text.

`banking.rule.upsert` payload:

```json
{"rule_id": null, "expected_version": null, "name": "Bank charges",
 "direction": "OUT", "text_op": "CONTAINS", "text_value": "charges",
 "amount_min": null, "amount_max": "500.0000", "bank_account_id": null,
 "account_id": "<uuid>", "tax_code": null, "party_id": null, "memo": null,
 "priority": null, "auto_apply": false}
```

Result: the rule (same keys as `banking/list_rules` items) and `created`.

`banking.rule.archive` payload `{"rule_id", "expected_version"}`; result the rule.

`banking.rule.reorder` payload `{"rule_ids": ["<uuid>", …]}`; result
`{"rules": [{"rule_id", "priority"}]}`.

`banking.rule.apply` payload
`{"book_id", "lines": [{"bank_line_id", "rule_id", "expected_rule_version": null}]}`;
result:

```json
{"categorised": 2, "already_categorised": 0, "refused": 1,
 "lines": [{"bank_line_id": "…", "rule_id": "…", "rule_name": "Bank charges",
            "outcome": "CATEGORISED", "journal_id": "…", "journal_number": 41,
            "reason": null}]}
```

Reads (`GET /api/v2/finance/reads/banking/<name>`):

`list_rules?status=ACTIVE|ARCHIVED` → `{items: [rule]}` in priority order. A
rule: `rule_id, name, status, priority, direction, text_op, text_value,
amount_min, amount_max, bank_account_id, bank_account_name, account_id,
account_number, account_name, tax_code, party_id, party_name, memo,
auto_apply, auto_apply_set_by_id, auto_apply_set_at, created_by_kind,
created_by_id, created_at, updated_by_id, updated_at, archived_by_id,
archived_at, row_version, applied_count`.

`preview_rules?bank_account_id=&rule_id=&candidate=<json>&limit=&cursor=` →
`{items, scanned, next_cursor}`. The read walks the review queue newest first,
`limit` lines at a time (`scanned`), and returns the lines at least one rule
matches (all rules, or only `rule_id`, or only the unsaved `candidate`). With
both `rule_id` and `candidate` the candidate stands in for that rule, which
previews an edit. An item: `bank_line_id, bank_account_id, bank_account_name, booking_date, amount,
currency, direction, description, payee, reference, matches: [{rule_id, name,
priority, wins}], winner: {rule_id, name, row_version, auto_apply, account_id,
tax_code, party_id, memo}`. `next_cursor` is present while the queue has more
lines, whether or not the page had matches. A `candidate` has `rule_id: null`.

`review_queue` items gain `rule_suggestion`: `null`, or
`{rule_id, name, row_version, auto_apply, account_id, tax_code, party_id, memo}`.

## Correctness properties

Property 1: matching ignores case and spacing. For any rule and line, changing
the letter case of the rule's text or the line's text, or the white space
around and between words, does not change whether the rule matches.
Validates: Requirements 2.1, 2.2, 2.5

Property 2: the winner is the first matching rule in priority order. For any
set of rules and any line, the winner is the matching active rule that is
least by (priority, created, id); archived rules never match; a line no rule
matches has no winner. Validates: Requirements 2.3, 2.4

Property 3: a preview never writes. For any rules and lines, the rules, the
bank lines, the journals and the command receipts are the same after any
number of previews (and review-queue reads) as before. Validates: Requirements 4.2

Property 4: applying twice changes nothing the second time. For any set of
matched lines, a second apply (same or new idempotency key) posts no journal,
changes no line, and reports no line as newly categorised.
Validates: Requirements 5.1, 5.5

Property 5: only the highest-priority rule categorises a line. For any line
several rules match, applying it posts exactly one entry, to the account of the
rule first in priority order; naming another rule is refused and posts nothing.
Validates: Requirements 2.4, 5.2

Property 6: workspaces are isolated. For any rule and lines in two workspaces,
one workspace's preview and review queue show none of the other's lines, and
applying the other's line id is refused as not found and leaves it untouched.
Validates: Requirements 8.1
