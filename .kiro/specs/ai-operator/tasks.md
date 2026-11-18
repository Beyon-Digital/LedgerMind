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
- [ ] 9. Container and eval cases per outcome; update tests that asserted immediate posting. (Written and compiling; not yet run: Docker's VM went read-only on a full disk.)

## 2b. Tool reach

- [ ] 10. Tool generator over `api/v2/ops.rs`, excluded list shared with 2a.
- [ ] 11. Domain groups and profile wiring.
- [ ] 12. Readable previews per write tool.
- [ ] 13. Eval cases per group and per outcome.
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
