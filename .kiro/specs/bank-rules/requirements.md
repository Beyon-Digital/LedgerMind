# Requirements: bank rules

Part of Stage 5 ("pay and bank at volume") of the firm release programme. A
firm that keeps many client books files the same kinds of bank line every
month; a rule lets a person say once how a kind of line is categorised.

Standing decisions that bound this feature: payment release always needs a
person; every AI write goes through the governed gate; a workspace never reads
another workspace's data.

## 1. Rules

1.1 A rule SHALL belong to one workspace and SHALL have a name that no other active rule in that workspace has.
1.2 A rule SHALL state a direction (money in or money out), one text condition (contains, equals or starts with), and optionally an amount (exact, or a range with either bound), and optionally one bank account.
1.3 A rule SHALL state its outcome: the account the line is categorised to, and optionally a tax code, a contact and a memo. WHEN a tax code is given THEN a contact SHALL be required, as it is when a person categorises a line.
1.4 WHEN a rule is saved THEN the system SHALL refuse an account, contact, tax code or bank account that does not exist in the workspace or is not active.
1.5 The system SHALL record who created a rule, who last changed it, who archived it and who last saved it with auto-apply on, each with the command that did it.
1.6 A workspace SHALL hold at most 200 active rules.
1.7 WHEN a rule is changed THEN the caller SHALL state the version it read, and the system SHALL refuse a stale version without changing the rule.

## 2. Matching

2.1 The text condition SHALL be tested against the line's description and against its payee, ignoring letter case and runs of white space; the condition holds when either satisfies it.
2.2 A rule SHALL match a line WHEN the direction is the same, the text condition holds, the line's amount satisfies the amount condition (bounds included), and the line is in the rule's bank account when one is stated.
2.3 Only active rules SHALL match.
2.4 WHEN several rules match a line THEN the winner SHALL be the one first in priority order (lowest priority number, then earliest created, then lowest id).
2.5 Amounts SHALL be compared as exact decimals.

## 3. Managing rules

3.1 The system SHALL create and update a rule (`banking.rule.upsert`), archive it (`banking.rule.archive`) and set the priority order of all active rules (`banking.rule.reorder`).
3.2 Managing rules SHALL need both `bank:match` and `journal:post`, the capabilities a person needs to categorise a line with a journal.
3.3 An archived rule SHALL stay readable and SHALL never be changed again.
3.4 WHEN the order is set THEN the request SHALL name every active rule exactly once; otherwise nothing changes.
3.5 A new rule SHALL be last in the order unless a priority is given.

3.6 A person who may manage rules SHALL be able to switch a rule off and on again (`banking.rule.set_paused`). WHILE a rule is off THEN it SHALL keep its place, name and content, and SHALL suggest and post nothing. Switching on a rule with auto-apply SHALL need what turning auto-apply on needs, and SHALL make that person the one it posts as.

## 4. Preview

4.1 The system SHALL list, for the lines awaiting review, the rules that match each line and which one wins (`banking/preview_rules`), optionally for one rule, one bank account, or a rule that has not been saved yet.
4.1a A preview of an unsaved rule SHALL need only what decides which lines match: the name and the account may still be missing.
4.2 The preview SHALL change nothing.
4.3 The preview and the rule list (`banking/list_rules`) SHALL need the capability the review queue needs.
4.4 The review queue (`banking/review_queue`) SHALL show, on each line a rule wins, that it is suggested by that rule, by name.

## 5. Apply

5.1 The system SHALL categorise a chosen set of lines by the rules that win them (`banking.rule.apply`), each line through `banking.line.categorize`, so a line is categorised at most once.
5.2 The request SHALL name, per line, the rule the person saw. WHEN that rule no longer wins the line THEN the line SHALL be refused and left as it is.
5.3 A request SHALL hold at most the batch limit of the API (100 lines) and SHALL be refused whole when it holds more.
5.4 The result SHALL say, per line, one of: categorised (with the entry), already categorised, or refused with the reason.
5.5 WHEN the same request is sent again THEN nothing SHALL be posted and the lines SHALL be reported as already categorised (or, with the same idempotency key, the first result SHALL be returned).
5.6 One line's refusal SHALL not stop the other lines.
5.7 Applying SHALL need what categorising needs: `bank:match`, and for each line whatever its entry needs.

## 6. At import

6.1 WHEN a statement import commits THEN lines a rule wins SHALL appear in the review queue as suggested by that rule, and SHALL not be posted.
6.2 A rule SHALL have an auto-apply flag, off by default.
6.3 Only a person (a signed-in user, never a service or an AI call) who holds `bank:match`, `journal:post` and `journal:adjust` SHALL be able to save a rule with auto-apply on.
6.4 WHEN a statement import commits and the winning rule of a new line has auto-apply on THEN the system SHALL categorise that line through `banking.line.categorize` under the current authority of the person who last saved the rule with auto-apply on, for at most 100 lines per commit. WHEN that person no longer holds the authority THEN nothing SHALL be posted.
6.5 WHEN an automatic categorisation is refused THEN the import SHALL still succeed and the line SHALL stay in the review queue with its suggestion.
6.5a The import read (`banking/get_import`) SHALL say how many of its lines rules posted (`posted_by_rules`).
6.6 Auto-apply SHALL be refused for a rule whose entry would be a bill or an invoice (any tax code, or money out to a contact): a person issues documents.

## 7. AI reach

7.1 A model SHALL be able to read the rule list and the preview.
7.2 A model SHALL NOT be offered rule management or the bulk apply; each has an explicit decision in `reach/decisions.rs`.
7.3 A model that wants a line categorised as a rule suggests SHALL use the existing `bank.categorize_line` tool, which is always held for a person.

## 8. Isolation

8.1 A rule SHALL match only lines of its own workspace, and a line id from another workspace SHALL be reported as not found.
