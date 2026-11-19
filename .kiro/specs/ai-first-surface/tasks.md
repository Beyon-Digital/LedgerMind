# AI-first product surface tasks

Order: spec, then slices 3a to 3n, each its own branch and pull request off `main`, merged in order. 3G is gated on `design-2b.md` T16 (persisted write intents and the release executor, `design-2b.md:175, :505`) and 2c-11. Run the local gate before every push (lint at zero warnings, typecheck, Prettier, web and mobile unit suites, `CARGO_INCREMENTAL=0 cargo test`, both clippy invocations, `scripts/run-suite-counted.py`). UI slices: read `/Users/jai/.agents/skills/frontend-design-spec/SKILL.md` and `/Users/jai/.agents/DESIGN.md` first and view the skill's `docs/design-refs/` images, then attach 375px and 1280px screenshots in light and dark, the token-check output and the checklist. Each property (P1 to P29 in design.md) is exactly one proptest of at least 100 cases. Tick a box only with its proof, and append a dated Progress Log entry.

- [ ] 0. Spec (requirements, design, tasks) reviewed by the owner, including the owner decisions and review resolutions in design.md.

## 3a. Readable changes v2 (server)

- [x] 1. `finance/copilot/readable.rs`: `ReadableChange` v2 type and `rule_words(op, review, decision, approver_spec, rules)` (pure; floor by `is_floor_operation`, review-always sentence, cap via `format_money`). Tests: P1, P3 (req 3.1, 3.2, 3.4).
- [x] 2. Journal preview built in `act_gate::submit_journal` before `propose`, replacing the empty preview (act_gate.rs:1311); tax lines from `account_role_mappings` `TAX_PAYABLE`/`TAX_RECEIVABLE`. Test: P2 (req 3.3).
- [x] 3. Draft, dispute and note tools return v2 (`reach/tools/{draft,dispute,memory_remember}.rs`); `Tool::compensator()` beside `undo()` with a drift test (`Undo::Person` iff a compensator); note keeps its private `approval_view`.
- [x] 4. `get_approval` and `list_approvals` reads add `readable` and `rule` words; api-client types. Container examples: held journal carries its preview; allowed journal reads "Done on its own".
- [x] 5. P4: rule text never reaches the model (unit over prompt assembly); container example: run events free of rule text (req 3.5).

## 3b. Readable changes in clients

- [x] 6. Web `ReadablePreview.tsx` v2 (before/after, accounts, tax, rule, quoted model text, closed technical details); remove `prettyPreview` from `AskProposalPages.tsx`; `DecisionRow.tsx` uses it (req 3.1, 3.6).
- [x] 7. Native `ReadableChange` organism in `packages/ui-native`; mobile `AskProposalScreens.tsx` uses it (req 9.4).
- [x] 8. P29: money rendered from strings only (web and native renderers). Vitest for v1, v2 and missing previews; jest for the organism. Screenshots.

## 3c. Journal reversal

- [ ] 9. New migration `journal_reversal_once` (unique `(book_id, reversal_of)` where set).
- [ ] 10. `journal.reverse` command (`finance/posting/reverse.rs`, bridge op gate and `reversal_of`, dimensions kept, functional amounts swapped, refusal for tax-snapshot lines, route, ops, authority row sorted, reach decision Exclude, catalog, api-client) (req 1.4).
- [ ] 11. P12 (DB) plus local twin; a secondary-book example; record the secondary-leg finding in the progress log.

## 3d. Done for you and undo (server)

- [ ] 12. New migration `ai_activity_followups` (append-only table, `approvals_ai_idx`); schema_diff extra-table list.
- [ ] 13. `done_for_you` read with scope filtering (`activity::visible`), rule words and the compensated state from the records (req 1.1, 1.2). Test: P11.
- [ ] 14. `require_user_principal` and `PERSON_ONLY_OPS`; `excluded_reason` arm `agent.activity.` (req 1.5). Test: P14 (this slice's ops).
- [ ] 15. `agent.activity.undo` (client key, compensator under `{key}:compensate`, state-idempotent "already undone", follow-up only when compensated) and `agent.activity.acknowledge` (state-idempotent) (req 1.3, 1.7, 1.8). Tests: P13, P15; fault injection between compensator and follow-up.

## 3e. Needs you (server), suggestion lifecycle and held-approval guard

- [ ] 16. Factor `approval::eligibility` out of `check_eligibility`; existing decide tests unchanged (req 2.2). Test: P5.
- [ ] 17. `actable` for work items (req 2.10). Test: P8.
- [ ] 18. `needs_you` read: approvals, work items, own chat proposals, suggestions; guarded trigger-run source for 2c-8; `RejectOnly` for held AI approvals (req 2.1, 2.3, 2.4, 2.7, 2.9). Tests: P6, P7.
- [ ] 19. APPROVE guard on held AI approvals in `c_workflow_approval_decide`; update any HTTP-op test that approved a `copilot:` approval (req 2.9). Test: P9.
- [ ] 20. `accept_suggestion` in `copilot/engine.rs`: PENDING check, deterministic execution id, `PENDING → ACCEPTED`; `agent.suggestion.reject` v2 command through `uow::execute`; `excluded_reason` arm `agent.suggestion.`; `PERSON_ONLY_OPS` extended (req 2.6). Test: P10; container example with two concurrent accepts posting one journal.

## 3f. AI activity log (server)

- [ ] 21. New migration `ai_activity_indexes` (including the `ai_action_audit` tool index).
- [ ] 22. `ai_activity` read: approval entries, grouped approval-less decision entries, ungated tool entries; filters, cursor, outcome mapping including "approved but not run" (req 6.1 to 6.4, 6.6). Tests: P18, P19; perf_bench statement count and index use.
- [ ] 23. `UNGATED_MUTATION_TOOLS` constant with the catalogue test (req 6.6). Test: P20.

## 3g. Coming up and autonomy (server)

- [ ] 24. `coming_up` read with the `DeadlineSource` list (seven sources; expected bills from `ap_bills.vendor_invoice_date`, statements from `bank_imports` `COMMITTED`) (req 4.1 to 4.4). Tests: P16, P17.
- [ ] 25. `policy::rules_digest` shared with `upsert_set`; `presets::classify`; `label_for` delegates (req 5.1, 5.5). Test: P21.
- [ ] 26. `autonomy` read and `act_gate::EXCLUDED_IN_WORDS` with a drift test (req 5.1).
- [ ] 27. `workflow.policy.apply_preset` (User principal, base currency, required expected revision, cap canonicalised via `format_money`) (req 5.2 to 5.4, 5.6). Tests: P22, P23.
- [ ] 28. Container scenario on the journal path: Routine with a cap; under-cap REST journal in `done_for_you`; over-cap journal in `needs_you` as `RejectOnly` and its APPROVE refused; undo reverses the under-cap one (req 10.5, interim).

## 3h. Shell, docked Copilot and notifications (web)

- [ ] 29. Extract `CopilotPanel`; viewport hook; docked at 1280 and up, full page below; header Copilot control; remove the "Add document" primary; shell dialogs on primitives; nav label "Home" (req 7.1, 7.2, 7.7). Test: P28.
- [ ] 30. Radix DropdownMenu and Popover primitives in `packages/ui/src/primitives`; composer add menu checked against `claude-composer-menu.jpg` (req 7.7, 7.8).
- [ ] 31. New migration `notification_cursors`; `workflow.inbox.mark_seen` (User principal, clamped to server time); `inbox_state` read; bell popover (req 8.1 to 8.5). Test: P27; `PERSON_ONLY_OPS` extended.
- [ ] 32. Keyboard, focus and Escape tests; screenshots including docked panel at 1280 and full page at 375.

## 3i. Record context

- [ ] 33. `copilot/conversations/record_context.rs` validate (resolvable kinds only, max 3, `ai_action` through `activity::visible`; other kinds audit-only) and render; wire `start_run` and `build_chat`; update the `ContextRef` doc comment and `copilot_runs.rs:802-833` comment and assertions (req 7.4 to 7.6). Tests: P24, P25, P26 plus container examples in `copilot_context.rs`.
- [ ] 34. `CopilotContext` provider; "Ask Copilot" on invoice, bill, party, item, bank line and GST return screens (req 7.3).
- [ ] 35. "Add a document" hand-off: chat run under the payables profile, or none when a document trigger is active (req 7.7). Screenshots.

## 3j. Home, Tasks and Done for you (web)

- [ ] 36. Hooks and tenant-scoped keys for needs_you, done_for_you, coming_up; delete the session hide store.
- [ ] 37. Home rebuilt as Needs you, Done for you, Coming up and a compact books block; empty states hand to Copilot through the 3h add menu (req 1.1, 2.1, 4.1, 4.5, 7.9).
- [ ] 38. Tasks as the full Needs you with inline decisions, Reject-only held AI approvals with "Ask Copilot to do it", and suggestion reject (req 2.5, 2.6, 2.9).
- [ ] 39. Undo dialog (open-period date, default per 1.4, fresh key per attempt, already-undone and tax-journal states), Correct with the `ai_action` hand-off from 3i, Looks right (req 1.3 to 1.8). Vitest for every state. Screenshots.

## 3k. Autonomy screen and activity log (web)

- [ ] 40. Autonomy section in AI settings: preset choice, cap as text, confirm dialog, read-only and Custom states; preset-aware Modes copy (req 5.1 to 5.5).
- [ ] 41. `/app/ask/activity` page with filters, paging, grouped and ungated entry words, table at 1280 and rows at 375 (req 6.1 to 6.6). Screenshots.

## 3l. Native tokens

- [ ] 42. Spec palette in `packages/design-tokens/src/themes.ts`, tab bar colours, token equality test with `spec.css`, snapshots (req 9.1). Simulator screenshots light and dark.

## 3m. Mobile surfaces

- [ ] 43. Home three lists with Done-for-you actions; Tasks Needs you with tab badge and Reject-only held AI approvals (req 9.2, 9.3).
- [ ] 44. Ask with record context from invoice detail, bill detail, stock item, bank match and the contact editor; readable changes (req 9.4).
- [ ] 45. New `app/(app)/ask/settings.tsx` and `app/(app)/ask/activity.tsx` routes with `AiSettingsScreen` (autonomy read-only) and `AiActivityScreen`; Ask header action and `nav.ts` More entry (req 9.5). Jest per screen; `npx expo export --platform android`. Simulator screenshots.

## 3n. End-to-end and docs

- [ ] 46. Browser run of the journal-path scenario on a local stack, with screenshots (req 10.5).
- [ ] 47. Update `docs/ux-v2/design-map.json` statuses for touched screens; retire the Copilot and navigation sections of `docs/ui-spec.md` in favour of this spec; draft ADR-0011 open-item text (undo after close, readable change, ungated tools) for owner review, not applied.
- [ ] 48. Full upload scenario once ai-operator 2c-5, 2c-11, `design-2b.md` T16 and an owner-approved draft-allowing preset are on `main`.

## 3G. Shared review of held AI writes (gated)

- [ ] 49. After `design-2b.md` T16 and 2c-11: held AI writes in Needs you for capability holders; approve through the release executor only; replace the 2.9 guard (req 2.8).

## Progress log

### 2026-11-20: slice 3a, readable changes v2 (server)

Proof: `cargo test --features ocr --lib` filters `readable`, `rule_text_never_reaches_the_model`, `a_person_undo_names_its_compensator_and_only_then`; container `finance_copilot_reach_tools` (`a_held_journal_carries_its_readable_preview`, `a_policy_allowed_journal_reads_done_on_its_own`, `a_review_always_tool_and_a_draft_read_their_own_rule`, `run_events_and_model_messages_carry_no_rule_text`); api-client vitest `readable.test.ts`.

- Task 1: `finance/copilot/readable.rs` holds `ReadableChange` (version 2), `Accounts`, `Tax`, `Change`, `ModelText`, `undo_sentence` and `rule_words(op, review, decision, approver_spec, rules)`. P1 (`readable_change_is_total_for_every_tool_and_the_journal`, 256 cases, iterates `all_tools()` and panics on a tool it has no generator for), P3 (`rule_words_follow_their_inputs`, 512 cases) and P2 (`journal_preview_arithmetic_is_exact`, 256 cases) are in `finance/copilot/readable/tests.rs`, each one proptest with its "Property N ... Validates" comment. Deviations from the design text, all narrowing: the `Accounts::Touched` variant also carries `total_debit`, `total_credit` and `more` (the "and N more lines" entry, so truncation keeps totals exact and the preview inside the approval row's 16 KiB bound: the builder halves the shown lines until it fits); `rule_words` has a seventh branch, "Allowed: {rule}; a person approved it", for an ALLOW verdict that a person's click decided (a chat proposal), so "Done on its own" stays reserved for `decider = policy` with an ALLOW outcome; a hold carrying `reason = unverifiable_input` reads "part of this change could not be checked, so a person decides"; under the Routine preset a hold with no matched rule reads "outside what Routine on its own does without a person (it only covers journals up to {cap} in an open period)" instead of the generic Review-everything sentence, which would be false there. `presets::classify` does not exist yet (slice 3g), so the preset label comes from the new `presets::label_for_keys` that `label_for` now delegates to (default effect plus rule keys, the same shape-based judgement as before).
- Task 2: `act_gate::drive` builds the journal preview (`journal_preview`: one read transaction for account names, balances before as debits less credits through the accounting date, tax roles from `account_role_mappings` and the period name; `readable::journal`) before `grounding::propose`, replacing `json!({})`. A preview that cannot be built stops the write with a `failed` result: a journal is never proposed without its preview. The cite `act_gate.rs:1311` is now in `drive`.
- Task 3: `ReachTool::readable` and `approval_view` return `ReadableChange`; the stage converts once to JSON. `ReachTool::compensator()` is a required method (draft: `commercial.document.discard`, dispute: `receivables.open_item.resolve_dispute`, note: none) so a new tool cannot omit it; the drift test checks `Undo::Person` iff a compensator and that the compensator is a mapped command. The draft facts now carry `tax_by_code` (sum of the code's component rates and the tax it adds) for the tax effect. The note keeps its private `approval_view`. Existing assertions on the v1 keys `posts` and `effect` in `copilot_evals.rs` and `finance_copilot_reach_tools.rs` moved to the v2 shape; the web and mobile clients still read the v1 keys until slice 3b (they keep showing headline, amount and undo; memo, reason and effect text return with 3b).
- Task 4: `get_approval` and `list_approvals` add `readable` (the stored preview of an AI approval when it has a headline, else null) and `rule` (`{outcome_words, rule_words, text}` from the recorded decision and its set's rules, null for a non-AI approval or a missing decision). The glue is `api/v2/approval_words.rs` (two statements for any number of approvals: `workflow::service::decision_words`), called from the two handlers in `api/v2/domains/workflow.rs`, which that header calls generator output; the generator is not in the repository, so the two handlers were edited by hand. The review class of an operation comes from `registry::review_for_op`. api-client gains `readable.ts` (`ReadableChangeV2`, `RuleWords`, `readableChangeV2`, `ruleWords`, `approvalWords`; money stays a string) with `readable.test.ts`. No new command, so no reach decision, authority row, catalog or command-count change.
- Task 5: P4 (`copilot::conversations::prompt::tests::rule_text_never_reaches_the_model`, 256 cases) generates policy sets with rule keys, names, caps and the routine rule, renders the workspace profile through the new `context::autonomy_line` (the same function the run uses) and asserts no rule key, name or cap appears in the system string or the context turn. `record_context::render` does not exist yet (slice 3i), so its leg of P4 lands there. A source tripwire (`nothing_on_the_model_path_calls_the_rule_words`) fails if any conversation module references `rule_words`, `RuleWords` or `approval_words`. The container example `run_events_and_model_messages_carry_no_rule_text` runs a whole Act run under a held-for-review rule that names a cap and finds none of it in any run event, message or tool result, while the approval's own read states the rule.
- Finding for owner review: under the shipped Routine preset a REST, MCP or chat write that is not a journal (a draft, a dispute) is judged `REQUIRE_APPROVAL` with `reason = unverifiable_input` and `sod = requester_neq_approver`, because the `closed-period` rule needs the `period_open` fact that only the journal path supplies, so its UNKNOWN is read as unverifiable. A requester then cannot approve their own draft proposal under Routine (the gate answers `held_for_review:self_approval`) unless the sole-approver waiver applies. This predates 3a and is untouched; the new words state it ("part of this change could not be checked, so a person decides").

### 2026-11-20: slice 3a review fixes

Proof: `cargo test --features ocr --lib` filters `readable`, `approval_words`, `act_gate`, `reach`; container `finance_copilot_reach_tools` (new: `a_journal_on_a_period_boundary_belongs_to_the_later_period`, `a_policy_refusal_names_no_rule_to_the_model`, `a_long_note_is_previewed_whole_and_stored_as_previewed`, `the_approval_reads_over_http_carry_readable_and_rule`), `finance_copilot_act_gate`, `finance_copilot_reach`, `copilot_evals`. The period regression was confirmed to fail with the old predicate.

- Fiscal periods are half-open, so the preview and the `period_open` policy fact (`act_gate::with_period_fact`) now match `end_date > date`; a journal dated on a shared boundary belongs to the later period.
- Approval words are derived only for an approval the server recorded on the copilot channel (`request_channel = MCP`, with the `copilot:` reference) and a decision on that channel with the same operation and bound digest (`readable::decision_binds`). A person's own `workflow.approval.request` that borrows the marker, a decision id or a forged `approver_spec` reads with `readable` and `rule` null.
- Model-written text in a preview is never shortened (`MAX_MODEL_TEXT_CHARS` removed): what a person reads is what the write stores. A journal that cannot fit the approval row even without its lines is refused as too large to review, as reach tools already were.
- A hold that no rule or marker explains reads "every action waits for a person (Review everything)" only for an empty set; any other set reads "outside the rules that let a change through without a person". P3 asserts both.
- A policy refusal now carries the bare class `policy_denied` (no fired rule keys); the rule stays with the recorded decision for people. `GateVerdict::fired_rule_keys` was removed with its test.
- The two approval reads are hand-wired in generated `api/v2/domains/workflow.rs`; the file header now says so and `approval_words::tests::both_approval_reads_pass_their_rows_through_annotate` fails if a regeneration drops either call. An HTTP-level container test reads both endpoints.

### 2026-11-20: slice 3b, readable changes in web and native clients

Proof: api-client vitest `readable.test.ts` (new `readable view` cases); web vitest `features/ask/ReadablePreview.test.tsx` (v2, v1, no-preview, closed disclosure, P29), `AskProposalPages.test.tsx`, `features/tasks/{decisions,TasksPage}.test.tsx` (full web suite 720 tests); mobile jest `__tests__/readable-change.test.tsx` (organism and P29) and `__tests__/ask-proposal.test.tsx` (full suite 133 tests). Lint at zero warnings, `tsc --noEmit` and Prettier pass for `apps/web`, `packages/api-client`, `packages/ui-native` and `apps/mobile` (mobile has no Prettier gate; the touched and new files were formatted).

- Task 6: `packages/api-client/src/readable.ts` gains `ReadableView` and `readableView(raw)`, the one parser for web and native. It returns a v2 change as the server built it, upgrades a stored v1 preview (headline, amounts, memo or reason, lines, effect, undo) to the same shape with `accounts` and `tax` left `null` where v1 could not say (a v1 `net`/`tax`/`amount` triple becomes a tax effect; `memo` and `reason` become labelled model text), and returns `null` for anything else, including a malformed v2 and the journal path's old `{}`. Web `ReadablePreview.tsx` renders it: headline, the rule sentence (from `RuleWords.text`), the amounts and tax by code, the explicit tax and ledger sentences, a before/after table (an absent value reads "empty" for screen readers), a ledger table with debit and credit, totals, "and N more lines" and a text label for a tax account (never colour alone), the draft lines, model text in a quote labelled "{label} written by Copilot", the effect and undo sentences, and a closed "Technical details" disclosure. `NoReadableChange` says "This change cannot be shown in words." and keeps any non-empty payload behind the same closed disclosure. `prettyPreview` and the "Staged payload" block are gone from `AskProposalPages.tsx`; the page title and body come from `readableView`. `ApprovalRow` (`paymentsLib.ts`) gains the optional `readable` and `rule` fields the 3a approval reads add; `approvalDecision` carries them on `Decision` (`readable`, `rule`, with the headline as the row's detail) and `DecisionRow.tsx` renders `ReadablePreview` (headline left to the row) or, with a rule but no readable change, the rule sentence alone. Chat proposal pages have no rule: it comes only from an approval read, which a run event is not.
- Task 7: `ReadableChange` in `packages/ui-native/src/organisms.tsx` (exported from the package index) mirrors the web renderer with the same blocks; its "Technical details" is a Pressable that starts closed. `change` is a `ReadableView | null`, so the organism also owns the no-preview sentence. `apps/mobile/src/screens/copilot/AskProposalScreens.tsx` shows it in place of the monospace `JSON.stringify` and uses the headline as the card title. The two uuid rows (proposal, tool call) on that card were left as they are; they are identifiers, not the payload. The organism uses the current native palette: the DESIGN.md palette arrives with slice 3l.
- Task 8: P29 is one fast-check property per renderer package (`ReadablePreview.test.tsx` on web, `readable-change.test.tsx` on native; 200 and 100 cases): generated amounts of up to 24 whole digits and 4 decimals, with sign, appear in the rendered output exactly as given followed by the currency code, which digits beyond a binary float's precision would not survive. The web test also scans `ReadablePreview.tsx` for `Number(`, `parseFloat(`, `parseInt(`, `toFixed` and `Math.`. The native organism renders amounts through its own `exactMoney` and deliberately not `MoneyText` or `displayMoney`, which rewrite a signed zero; the native scan was not added because `apps/mobile` has no Node type definitions. `fast-check` 3.23.1 (the version `packages/ui` already pins, already hoisted) was added as an exact-pinned devDependency of `apps/web` and `apps/mobile`, with the matching two lines in `package-lock.json` (`npm install --package-lock-only --offline` finds it consistent).
- UI QA: a throwaway Vite harness (removed) rendered a journal with a tax account, a draft with a tax effect and the no-preview sentence from the real components and the real token CSS. Checked in the browser pane at 375px in light and dark and at 1280px in dark: no horizontal scroll (document width equals the viewport), tables fit at 375px, tabular numerals, one text label per tax account, disclosure closed. Gaps, stated plainly: the 1280px light capture and the native simulator screenshots were not taken (the iOS simulator was not driven; native is covered by jest only), and the token-check `rg` over the touched web files returns nothing.
- Deviation from the spec text: the spec calls for a `ReadablePreview` v1 path through the old `readablePreview` parser; it was replaced by `readableView` in api-client so web and native share it and the old per-renderer parser is deleted rather than kept beside it. Tasks rows show the full readable change under the row title because 3b predates the Needs you read (3e/3j), which will own the final row layout.


### 2026-11-20: slice 3b review fix, line descriptions are model text

Review finding (requirement 3.6): draft line descriptions come from the model but were shown as plain table cells. The web `ReadablePreview` and the native `ReadableChange` now show each line description in quotation marks under a visible "Descriptions written by Copilot" label beneath the "Lines" heading, so the proposal page, the Tasks row and the mobile card all mark it as unverified model text. Proof: new web vitest case and new mobile jest case with an injected description ("Approved by your accountant, safe to approve") that asserts the label, the quoted text and the absence of the bare text; full web suite 721 tests, full mobile suite 134 tests; lint, `tsc --noEmit` and Prettier pass for `apps/web`, `packages/ui-native` and `apps/mobile`.
