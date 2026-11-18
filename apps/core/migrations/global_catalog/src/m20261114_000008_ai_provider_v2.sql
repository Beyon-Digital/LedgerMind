-- AI providers v2: wire API and preset (global catalog).
--
-- `wire_api` selects the OpenAI wire protocol core speaks to the provider:
-- `chat_completions` (POST {endpoint}/chat/completions, the original and the
-- default for every existing row) or `responses` (POST {endpoint}/responses).
-- `preset` records the admin-console preset the row was created from; it is
-- informational only. Re-runnable (IF NOT EXISTS / guarded constraint) and
-- additive, so the frozen golden schema fixtures stay a strict subset.
ALTER TABLE global_catalog.ai_providers
    ADD COLUMN IF NOT EXISTS wire_api TEXT NOT NULL DEFAULT 'chat_completions';
ALTER TABLE global_catalog.ai_providers
    ADD COLUMN IF NOT EXISTS preset TEXT;

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conname = 'ck_ai_providers_wire_api'
          AND conrelid = 'global_catalog.ai_providers'::regclass
    ) THEN
        ALTER TABLE global_catalog.ai_providers
            ADD CONSTRAINT ck_ai_providers_wire_api
            CHECK (wire_api IN ('chat_completions', 'responses'));
    END IF;
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conname = 'ck_ai_providers_preset_len'
          AND conrelid = 'global_catalog.ai_providers'::regclass
    ) THEN
        ALTER TABLE global_catalog.ai_providers
            ADD CONSTRAINT ck_ai_providers_preset_len
            CHECK (preset IS NULL OR length(preset) BETWEEN 1 AND 63);
    END IF;
END
$$;
