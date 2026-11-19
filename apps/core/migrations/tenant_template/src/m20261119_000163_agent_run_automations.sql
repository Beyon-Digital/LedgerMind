-- Phase 2c-3: an automation can start an agent run.
--
-- `agent_automations` already carries the human activate step, the mandatory
-- run budget, the CAS and frozen-field guard, due dispatch and the authority
-- rows, so a trigger is one more row kind rather than a parallel table:
--   * action_kind AGENT_RUN with schedule_kind EVENT (started by something
--     that happened: a document parsed, a bank import committed) or DAILY
--     (started by the clock at an hour of the UTC day);
--   * the person who activated the row is the person the run acts as
--     (run_as_user_id); the API cannot name the worker principal, so an
--     AGENT_RUN row leaves worker_principal_id empty;
--   * a per-day count (runs_day, runs_today) next to the lifetime budget
--     (max_runs / runs_count), both enforced when the run is queued.
--
-- The two kind checks were declared inline, so Postgres named them
-- <table>_<column>_check. Fail loudly if either is missing, so a wrong guess
-- can never leave the old, narrower check in place.
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conname = 'agent_automations_schedule_kind_check'
          AND conrelid = 'agent_automations'::regclass
    ) THEN
        RAISE EXCEPTION 'agent_automations_schedule_kind_check is missing';
    END IF;
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conname = 'agent_automations_action_kind_check'
          AND conrelid = 'agent_automations'::regclass
    ) THEN
        RAISE EXCEPTION 'agent_automations_action_kind_check is missing';
    END IF;
END $$;

ALTER TABLE agent_automations DROP CONSTRAINT agent_automations_schedule_kind_check;
ALTER TABLE agent_automations ADD CONSTRAINT agent_automations_schedule_kind_check
    CHECK (schedule_kind IN ('ONCE', 'INTERVAL', 'NONE', 'EVENT', 'DAILY'));
ALTER TABLE agent_automations DROP CONSTRAINT agent_automations_action_kind_check;
ALTER TABLE agent_automations ADD CONSTRAINT agent_automations_action_kind_check
    CHECK (action_kind IN ('NONE', 'TOOL_READ', 'TOOL_PREVIEW', 'AGENT_RUN'));

ALTER TABLE agent_automations ALTER COLUMN worker_principal_id DROP NOT NULL;
ALTER TABLE agent_automations ADD COLUMN IF NOT EXISTS run_as_user_id UUID;
ALTER TABLE agent_automations ADD COLUMN IF NOT EXISTS runs_day DATE;
ALTER TABLE agent_automations
    ADD COLUMN IF NOT EXISTS runs_today INT NOT NULL DEFAULT 0 CHECK (runs_today >= 0);

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conname = 'ck_agent_automations_agent_run'
          AND conrelid = 'agent_automations'::regclass
    ) THEN
        ALTER TABLE agent_automations ADD CONSTRAINT ck_agent_automations_agent_run CHECK (
            -- AGENT_RUN pairs with EVENT or DAILY and with nothing else.
            ((action_kind = 'AGENT_RUN') = (schedule_kind IN ('EVENT', 'DAILY')))
            -- Only an AGENT_RUN row may lack a worker principal.
            AND (action_kind = 'AGENT_RUN' OR worker_principal_id IS NOT NULL)
            -- An active trigger always names the person it acts as.
            AND (action_kind <> 'AGENT_RUN' OR state <> 'ACTIVE' OR run_as_user_id IS NOT NULL)
        );
    END IF;
END $$;

-- One live trigger of each kind per workspace entity.
CREATE UNIQUE INDEX IF NOT EXISTS agent_automations_agent_run_trigger
    ON agent_automations (entity_id, (action ->> 'trigger'))
    WHERE action_kind = 'AGENT_RUN' AND state <> 'CANCELLED';
