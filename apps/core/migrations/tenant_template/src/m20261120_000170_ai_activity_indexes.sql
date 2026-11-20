-- Phase 3f (requirements 6.1 to 6.3 and 6.6): the AI activity log.
--
-- The log lists three kinds of entry newest first, each by keyset: governed AI
-- writes (one per approval), AI policy decisions that never produced an
-- approval (a refusal, or a stop before the approval was requested), and the
-- audit rows of the mutation tools that do not pass the gate. Nothing here
-- changes a row; these are the indexes the reads need so that a page costs the
-- page and not the history: each is ordered exactly as its read orders
-- (`created_at DESC` then the key, descending), so Postgres reads the first
-- rows of the index and stops at the LIMIT instead of sorting the table.
--
-- The partial predicates are written exactly as the reads write them
-- (`proposal_ref LIKE 'copilot:%'`, `input_facts ? 'agent_channel'`,
-- `action_kind = 'TOOL_INVOKED'` and the tool list), so the planner can prove
-- them; a bound parameter in their place would not match.

-- AI approvals of one entity, newest first. Supersedes `approvals_ai_idx`
-- (migration 000168), which is a prefix of this index and cannot satisfy the
-- key tie-break of the order, so every page of Done for you and of the log
-- sorted the entity's whole AI history.
CREATE INDEX IF NOT EXISTS approvals_ai_keyset_idx
    ON approvals (entity_id, created_at DESC, approval_id DESC)
    WHERE proposal_ref LIKE 'copilot:%';
DROP INDEX IF EXISTS approvals_ai_idx;

-- AI policy decisions of one entity, newest first. `agent_channel` is a fact
-- the gate writes on every AI evaluation and a person's command never carries.
CREATE INDEX IF NOT EXISTS policy_decisions_ai_idx
    ON policy_decisions (entity_id, created_at DESC, decision_id DESC)
    WHERE input_facts ? 'agent_channel';

-- An approval's policy decision, by the id in `policy_versions`. The log asks
-- which decisions have an approval; without this each probe scans approvals.
CREATE INDEX IF NOT EXISTS approvals_decision_idx
    ON approvals ((policy_versions->>'policy_decision_id'));

-- The calls of the mutation tools that do not pass the gate, of one tenant,
-- newest first. Every tool invocation, read-only or not, writes a TOOL_INVOKED
-- row before dispatch and nearly all of them are reads, so the index holds only
-- the rows of the listed tools. The list is `UNGATED_MUTATION_TOOLS`
-- (`copilot/tools.rs`); a test fails when the two differ, and adding a tool to
-- the list needs a migration that replaces this index.
CREATE INDEX IF NOT EXISTS ai_action_audit_tool_idx
    ON ai_action_audit (tenant_id, created_at DESC, id DESC)
    WHERE action_kind = 'TOOL_INVOKED'
      AND operation_ref IN ('create_tax_code', 'deactivate_tax_code', 'enable_tax_pack', 'delete_media');
