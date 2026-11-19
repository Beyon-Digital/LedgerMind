# AI-first product surface tasks

Order: spec, then slices 3a to 3n, each its own branch and pull request off `main`, merged in order. 3G is gated on `design-2b.md` T16 (persisted write intents and the release executor, `design-2b.md:175, :505`) and 2c-11. Run the local gate before every push (lint at zero warnings, typecheck, Prettier, web and mobile unit suites, `CARGO_INCREMENTAL=0 cargo test`, both clippy invocations, `scripts/run-suite-counted.py`). UI slices: read `/Users/jai/.agents/skills/frontend-design-spec/SKILL.md` and `/Users/jai/.agents/DESIGN.md` first and view the skill's `docs/design-refs/` images, then attach 375px and 1280px screenshots in light and dark, the token-check output and the checklist. Each property (P1 to P29 in design.md) is exactly one proptest of at least 100 cases. Tick a box only with its proof, and append a dated Progress Log entry.

- [ ] 0. Spec (requirements, design, tasks) reviewed by the owner, including the owner decisions and review resolutions in design.md.

## 3a. Readable changes v2 (server)

- [ ] 1. `finance/copilot/readable.rs`: `ReadableChange` v2 type and `rule_words(op, review, decision, approver_spec, rules)` (pure; floor by `is_floor_operation`, review-always sentence, cap via `format_money`). Tests: P1, P3 (req 3.1, 3.2, 3.4).
- [ ] 2. Journal preview built in `act_gate::submit_journal` before `propose`, replacing the empty preview (act_gate.rs:1311); tax lines from `account_role_mappings` `TAX_PAYABLE`/`TAX_RECEIVABLE`. Test: P2 (req 3.3).
- [ ] 3. Draft, dispute and note tools return v2 (`reach/tools/{draft,dispute,memory_remember}.rs`); `Tool::compensator()` beside `undo()` with a drift test (`Undo::Person` iff a compensator); note keeps its private `approval_view`.
- [ ] 4. `get_approval` and `list_approvals` reads add `readable` and `rule` words; api-client types. Container examples: held journal carries its preview; allowed journal reads "Done on its own".
- [ ] 5. P4: rule text never reaches the model (unit over prompt assembly); container example: run events free of rule text (req 3.5).

## 3b. Readable changes in clients

- [ ] 6. Web `ReadablePreview.tsx` v2 (before/after, accounts, tax, rule, quoted model text, closed technical details); remove `prettyPreview` from `AskProposalPages.tsx`; `DecisionRow.tsx` uses it (req 3.1, 3.6).
- [ ] 7. Native `ReadableChange` organism in `packages/ui-native`; mobile `AskProposalScreens.tsx` uses it (req 9.4).
- [ ] 8. P29: money rendered from strings only (web and native renderers). Vitest for v1, v2 and missing previews; jest for the organism. Screenshots.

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
