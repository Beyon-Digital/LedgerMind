-- Phase 2c-2: a run records where it came from. Every existing run is a chat
-- run (the default). A trigger run is started by the platform, not by a
-- person's message: it names the automation row that authorised it, the kind
-- of trigger, the entity it is scoped to and the subject it acts on.
--
-- Origin decides who may drive the run after it parks: an API process spawns
-- a chat run's continuation, but a trigger run's continuation is always
-- enqueued as an `agent.run` job for the worker, so crash recovery, approval,
-- rejection and expiry never run a triggered model turn inside a request.
ALTER TABLE ai_runs ADD COLUMN IF NOT EXISTS origin VARCHAR(15) NOT NULL DEFAULT 'chat';
ALTER TABLE ai_runs ADD COLUMN IF NOT EXISTS automation_id UUID REFERENCES agent_automations(automation_id);
ALTER TABLE ai_runs ADD COLUMN IF NOT EXISTS trigger_kind VARCHAR(31);
ALTER TABLE ai_runs ADD COLUMN IF NOT EXISTS trigger_entity_id UUID;
ALTER TABLE ai_runs ADD COLUMN IF NOT EXISTS trigger_subject JSONB;

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conname = 'ck_ai_runs_origin' AND conrelid = 'ai_runs'::regclass
    ) THEN
        ALTER TABLE ai_runs ADD CONSTRAINT ck_ai_runs_origin CHECK (
            (origin = 'chat' AND automation_id IS NULL AND trigger_kind IS NULL
                AND trigger_entity_id IS NULL AND trigger_subject IS NULL)
            OR (origin = 'trigger' AND automation_id IS NOT NULL
                AND trigger_kind IN ('DOCUMENT_REGISTERED', 'BANK_IMPORT_COMMITTED', 'DAILY_SWEEP')
                AND trigger_entity_id IS NOT NULL)
        );
    END IF;
END $$;

CREATE INDEX IF NOT EXISTS idx_ai_runs_trigger_open
    ON ai_runs (trigger_entity_id, status)
    WHERE origin = 'trigger' AND finished_at IS NULL;
