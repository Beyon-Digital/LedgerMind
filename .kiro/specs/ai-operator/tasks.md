# AI operator tasks

Tick boxes as work lands and append dated entries to the progress log. Run the CI-equivalent local gate before every push.

## 2a. Governed write path

- [x] 1. Evaluator: add `fact_gte`, `fact_lte`, `fact_in` with property tests (req 1.9).
- [x] 2. `approval::decide_by_policy` and its container test (1.2).
- [x] 3. `apply_floor` and `refuse_excluded` with property tests (1.6, 1.7).
- [x] 4. `collect_facts` for journal writes (1.8).
- [x] 5. Rewrite `act_gate::submit` around the verdict chain; add `ActVerdict::Held`; remove the self-approval (1.1 to 1.5, 1.11, 1.12).
- [x] 6. Route `tools::invoke`, MCP and `command_gate` callers through it with their channel (1.1).
- [x] 7. Presets as data and the activation command path (1.10).
- [x] 8. Delete `copilot/automation.rs`; update `AGENTS.md` and mark ADR-0011 implemented for 2a.
- [x] 9. Container and eval cases per outcome; update tests that asserted immediate posting. (Passing: container suite 698 executed, 697 passed, the one Docker-startup flake passed on rerun.)

## 2b. Tool reach

- [~] 10. (PR-A done; PR-B done: fail-closed `ActGrant`, `GrantCheck`, `peek_receipt`, `act_gate::submit_command`, sealed `StagedWrite`; PR-C to E pending) Decision table over `api/v2/ops.rs` (PR-A done: `finance/copilot/reach/{decision,decisions}.rs`, 334 rows, tripwire tests in `api/v2/reach_coverage.rs`). The design (`design-2b.md`) replaces generation with a registry-checked hand-written table because no generator source exists; requirement 2.1 amendment is owner decision 7.
- [x] 11. Domain groups and profile wiring. (PR-C: grants for ar/ap profiles; ceilings checked in the gate.)
- [x] 12. Readable previews per write tool. (PR-E tools render previews; PR-D event and web card.)
- [~] 13. Eval cases per group and per outcome. (PR-E: container cases per tool, outcome and desk in `finance_copilot_reach_tools.rs`; scripted eval-matrix cases still to add.)
- [ ] 14. Bill update (Phase 1 backlog) as the first new payables command if still missing.

## 2d. Context and memory

- [ ] 15. Business profile in the system prompt.
- [ ] 16. Attachments to the model as data.
- [ ] 17. Memory record and a real forget command.
- [ ] 18. Token streaming.

## 2c. Triggers

- [ ] 19. `agent.run` worker job.
- [ ] 20. Document-registered trigger (extract, draft).
- [ ] 21. Bank-import-committed trigger (match).
- [ ] 22. Daily sweep.
- [ ] 23. Redis fanout; OCR in the hosted image; email-in.

## 2e. Accountability

- [ ] 24. Provider, model and token columns; rollup read.
- [ ] 25. Live eval adapter bound.
- [ ] 26. Vault-key capability flag (Phase 1 backlog).

## Progress log

* 2026-11-18: spec written; 2a started on branch `feat/ai-operator-2a`.
* 2026-11-18: 2a code done. `act_gate::submit_journal` now takes an `Origin` and runs intent -> excluded check -> facts -> recorded policy decision (`workflow::service::evaluate_agent_write`, in a plain tenant tx because the explicit evaluate command needs `policy:manage`) -> floor -> DENY / Held / ALLOW-by-policy (`approval::decide_by_policy`, actor kind POLICY, stand-in membership from `digest::policy_actor_identity`). `tools::invoke` derives Origin (execution id means a person approved the proposal); `invoke_with_origin` is used by MCP. `copilot/automation.rs` deleted. Presets in `finance/copilot/presets.rs`. Unit and property tests pass (act_gate 8, presets 3). Container tests for each outcome are written and compile but have not run: the host disk filled and Docker's VM went read-only.
* 2026-11-18: 2a PR #146 opened (CI pending, Auto-fix on). 2b design workflow (19 agents: 6 domain classifiers, 2 scouts, 3 designs, 3 judges, synthesis, 3 attackers with 34 objections, revision) saved as `design-2b.md`. Chosen: typed hand-written reach table kept out of `tool_specs()`, sealed `StagedWrite`, fail-closed uow `ActGrant`, digest- and facts-bound park/approve/execute, chat-only slice 1 (draft invoice, draft bill, dispute item), split into PRs A to E. 2b PR-A done on branch `feat/ai-operator-2b`: decision table for all 333 mounted commands (24 not-for-model, 1 gate-native, 1 floor, 2 offered, 43 planned, 151 always-review, 112 excluded) plus coverage, authority, name-lint, gate-agreement and golden-catalog tests. No behaviour change.
* 2026-11-18: 2b PR-B built on `feat/ai-operator-2b-grant` (stacked on PR-A). An adversarial review (4 lenses, 34 agents, every finding independently verified) confirmed 25 findings. Fixed in PR-B: replaying a DENIED or FAILED receipt was reported as a committed write (`BridgedOutcome::from_execution` now judges replays by recorded state); a missing amount silently dropped the amount fact (`ReachTool::amount_bearing`, refused at stage and submit); a tool stamping a source version without an `observe` hook lost the in-tx material-change check (refused at submit; the grant also denies `source_version_unobserved`); receipt-first replay now binds to the approved write (recorded request digest must equal the staged digest, so a reused execution id with another payload is `IDEMPOTENCY_CONFLICT`), checks the receipt's principal, and fails closed on a lookup error; held approvals no longer get the 900s TTL; a write that did not commit revokes its approval; terminal-approval conflicts map to a refusal; the nonce is kept inside the JS safe-integer range; float rejection moved into `stage_in`; a source-scan test forbids spawning in the services behind OFFER rows.
  Carry-overs recorded, not done in PR-B: (1) defence in depth: an AI-lane context flag so `uow::execute` refuses any write with no grant (the grant is fail-open by absence; the wrapper plus spawn scan and tripwire are the guards today); (2) `StagedWrite::from_parked` and approve-time staleness binding belong to PR-C where parking exists; (3) deploy note: durable 2a journal executions in flight across the release get a different approval request identity because the nonce is now derived from the anchor; (4) test matrix gaps for PR-C/E: Always-upgrade, expired approval, cross-tenant approval, missing capability, wrong profile, uow-level no-grant-unchanged tests; (5) per-tool result allowlist and the 16 KiB preview check before the approval request land with PR-D/E.
* 2026-11-19: 2b PR-C built on `feat/ai-operator-2b-runs` (stacked on PR-B): migration 000157 `ai_runs.profile`; `Run`/`NewRun`/`StartRunRequest.profile` (validated at run start: declared profile with a reach grant, act mode only); `reach/{grants,registry}.rs` (registry empty until PR-E and kept out of `tool_specs()`); profile-, mode-, ceiling- and scope-aware `reach::gate::{ReachBinding::from_run,check,specs_for}`; runner merges reach specs from the run row's profile, stages BEFORE parking (normalised payload plus bound digest, facts hash and preview in the proposal target), refuses bad calls and stage-time policy DENY inline, and on approve re-derives the binding from the RUN ROW and calls `tools::invoke_reach` (receipt-first replay, then re-stage and compare to the parked digest and facts hash, then the governed gate with the person's decision); recovery uses the same dispatch and scope derivation; `agent.ap_specialist` ceiling gains `bill:draft`. A 27-agent adversarial review confirmed 20 findings; fixed: crash-recovery scope for reach tools, receipt-first before re-stage (a redispatch after the write landed no longer settles `preview_stale`), tool scope enforced when listing and staging, fixed error classes to the model (no infrastructure text or capability names), gate refusals no longer reported as `scope revoked`, stage-time DENY. Deferred (recorded): (1) `effect_kind_of` reads the static registry while the engine dispatches from its injectable list: only affects tests with injected tools; (2) `ReachGrant.principal_kinds` / `ReachBinding.principal` (chat is User-only today; add when a non-chat surface exists); (3) readable preview rendering, the `tool.approval_required` event and the web card are PR-D; (4) the three real tools are PR-E.
* 2026-11-19: 2b PR-E built on `feat/ai-operator-2b-tools` (stacked on PR-C): the slice-1 tools `ar.draft_invoice`, `ap.draft_bill` (commercial.document.draft) and `ar.dispute_item` (receivables.open_item.dispute) registered in the reach registry. Strict normalisation (closed schemas, pinned kind, exact scales, never rounded, bounded text), read-only facts (gross from the real document calculator with tax codes loaded in a read transaction, `party_known` from party status and role, the open item's amount, currency and version), a dispute observer that reads the item version under a row lock in the write's transaction, and structured previews. Container tests drive each tool through a profile-bound chat run; unit and property tests cover normalisation, pins, schemas and reachability.
  Tool review (15 agents, 11 findings confirmed). Fixed: an inactive or wrong-role counterparty (vendor on an invoice, customer on a bill) is now refused inline at staging and at the click, since nothing downstream checks it; invisible formatting (bidi overrides, zero-width, separators) is refused in free text; only supported currencies; quantity and unit price bounded to NUMERIC(28,8). Carry-overs: (1) a gross-parity container test (inclusive and exclusive tax, fractional discount) comparing the parked amount with the created draft's recalculated totals; (2) `similar_open_drafts` fact and duplicate warning, and the prior-history clause of `party_known` (owner decision 4); (3) an in-transaction observer test that bumps only `event_seq`; (4) optionally enforce the party role in `drafts::create_draft` for every caller.
* 2026-11-19: 2b PR-D on `feat/ai-operator-2b-tools` (same PR as PR-E): the `tool.approval_required` event now carries the staged write's readable preview; the web approval page renders it as a readable change (headline, before-tax, tax and total in tabular numerals, lines, the assistant's note or reason labelled as unverified, what it changes and how to undo it) with the raw payload behind a closed "Show technical details" disclosure; staging refuses a preview over 16 KiB. Web: 613 tests pass (run with `NODE_OPTIONS=--no-experimental-webstorage` on Node 26, whose built-in `localStorage` shadows jsdom's; CI's Node is unaffected), lint and typecheck clean. Not done: screenshot QA at 375/1280 light/dark (the page needs a live run; covered by component tests only).
