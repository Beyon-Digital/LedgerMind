-- Per-provider limits and capabilities. All additive and nullable so existing
-- rows keep today's behaviour: NULL limits fall back to the platform defaults,
-- and an empty capabilities object means "unknown", not "unsupported".
ALTER TABLE global_catalog.ai_providers
    ADD COLUMN IF NOT EXISTS max_output_tokens INTEGER;
ALTER TABLE global_catalog.ai_providers
    ADD COLUMN IF NOT EXISTS context_window INTEGER;
ALTER TABLE global_catalog.ai_providers
    ADD COLUMN IF NOT EXISTS capabilities JSONB NOT NULL DEFAULT '{}'::jsonb;

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conname = 'ck_ai_providers_limits'
          AND conrelid = 'global_catalog.ai_providers'::regclass
    ) THEN
        ALTER TABLE global_catalog.ai_providers
            ADD CONSTRAINT ck_ai_providers_limits
            CHECK (
                (max_output_tokens IS NULL OR max_output_tokens BETWEEN 16 AND 1000000)
                AND (context_window IS NULL OR context_window BETWEEN 1024 AND 10000000)
                AND (max_output_tokens IS NULL OR context_window IS NULL
                     OR max_output_tokens <= context_window)
                AND jsonb_typeof(capabilities) = 'object'
            );
    END IF;
END
$$;
