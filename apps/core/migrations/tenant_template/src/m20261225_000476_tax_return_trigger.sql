-- A run may be started by the GST return operator (spec india-gst-returns,
-- requirement 10). The check was named when it was made, so a wrong guess
-- cannot leave the old, narrower one in place unseen.
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conname = 'ck_ai_runs_origin' AND conrelid = 'ai_runs'::regclass
    ) THEN
        RAISE EXCEPTION 'ck_ai_runs_origin is missing';
    END IF;
END $$;

ALTER TABLE ai_runs DROP CONSTRAINT ck_ai_runs_origin;
ALTER TABLE ai_runs ADD CONSTRAINT ck_ai_runs_origin CHECK (
    (origin = 'chat' AND automation_id IS NULL AND trigger_kind IS NULL
        AND trigger_entity_id IS NULL AND trigger_subject IS NULL)
    OR (origin = 'trigger' AND automation_id IS NOT NULL
        AND trigger_kind IN ('DOCUMENT_REGISTERED', 'BANK_IMPORT_COMMITTED', 'DAILY_SWEEP',
                             'TAX_RETURN_PREP')
        AND trigger_entity_id IS NOT NULL)
);

-- The operator counts what it has already submitted for one return.
CREATE INDEX IF NOT EXISTS idx_ai_runs_tax_return
    ON ai_runs (trigger_entity_id, (trigger_subject ->> 'registration_id'))
    WHERE trigger_kind = 'TAX_RETURN_PREP';
