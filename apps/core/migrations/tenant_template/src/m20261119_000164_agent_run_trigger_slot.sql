-- A trigger row holds its kind's slot only while it can still run. EXHAUSTED
-- and CANCELLED are terminal and DISABLED can never be activated again, so
-- none of them may block a fresh trigger of the same kind. NEEDS_REVIEW,
-- ACTIVE and SUSPENDED can still reach ACTIVE and keep the slot.
DROP INDEX IF EXISTS agent_automations_agent_run_trigger;

CREATE UNIQUE INDEX agent_automations_agent_run_trigger
    ON agent_automations (entity_id, (action ->> 'trigger'))
    WHERE action_kind = 'AGENT_RUN'
      AND state IN ('NEEDS_REVIEW', 'ACTIVE', 'SUSPENDED');
